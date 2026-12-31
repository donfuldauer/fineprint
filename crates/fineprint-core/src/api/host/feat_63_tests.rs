// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Text boxes, copies by static abilities, keywords and sizes of linked cards, open zones, and the
//! effects of `table_natives` (REQ-DSL-010, REQ-LAYER-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceSession, ChoiceValue, Status};
use crate::interp::{EvalContext, InterpEnv};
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

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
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

const LINK: &str = "action.linked.exiled.test";

/// Exiles `cards` with `source`, under [`LINK`].
fn link(w: &mut World, source: ObjectId, cards: Vec<ObjectId>) {
    use crate::effects::{FlowHost, Remembered};
    let store = fineprint_dsl::effect::MemoryStore::Linked;
    FlowHost::remember(w, Some(source), LINK, store, Remembered::Objects(cards)).unwrap();
    live(w);
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn rule(more: Value) -> Value {
    let mut rule = json!({"type":"RULE"});
    for (key, value) in more.as_object().unwrap() {
        rule[key] = value.clone();
    }
    json!([{"kind":"STATIC","abilityId":"test.rule","effects":[rule]}])
}

fn keyword(name: &str) -> Value {
    json!([{"kind":"KEYWORD","abilityId":"test.keyword","keyword":name}])
}

fn has(w: &World, id: ObjectId, name: &str) -> bool {
    let view = InterpEnv::object(w, id).unwrap();
    let list = &view.characteristics.abilities;
    list.iter()
        .any(|a| matches!(a, fineprint_dsl::ability::AbilityAST::Keyword(k) if k.keyword == name))
}

fn chosen(w: &World, id: ObjectId, key: &str) -> Option<crate::memory::ChoiceValue> {
    w.memories.get(id).and_then(|m| m.choice(key)).cloned()
}

fn context(source: ObjectId) -> EvalContext {
    super::environment::context(P1, source)
}

fn offered(w: &World, p: PlayerId, card: ObjectId) -> bool {
    w.priority_actions(p)
        .iter()
        .any(|a| matches!(a, ChoiceResponse::InitiateCast { object, .. } if *object == card))
}

fn end_turn(w: &mut World) {
    w.fire_hooks(crate::effects::TurnEvent::CleanupStep)
        .unwrap();
}

/// REQ-DSL-010. CR 607.2d. A type is noted once by a permanent.
#[test]
fn req_dsl_010_noted_type() {
    let (w, source) = main_phase();
    let step = native("native.choice.note_type", json!({}));
    let one = told(&w, context(source), step.clone(), &["Goblin"]);
    let goblin = crate::memory::ChoiceValue::CreatureType("Goblin".into());
    assert_eq!(chosen(&one, source, "chosenType"), Some(goblin.clone()));
    let two = told(&one, context(source), step, &["Goblin"]);
    assert_ne!(chosen(&two, source, "chosenType"), Some(goblin));
}

/// REQ-DSL-010. CR 509.1b. An attacker is blocked by one pile, or by what isn't divided.
#[test]
fn req_dsl_010_piles_of_blockers() {
    let (mut w, source) = main_phase();
    let [a, b, c] = [0; 3].map(|_| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    set(&mut w, c, keyword("FLYING"));
    let at = crate::permanent::AttackTarget::Player(P2);
    let attack = crate::permanent::AttackState::Attacking(Some(at));
    w.permanents.set_attack(source, attack).unwrap();
    let flying = json!({"pred":"HAS_KEYWORD","keyword":"FLYING"});
    let ground = json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"op":"NOT","condition":flying}]});
    let step = native(
        "native.combat.block_piles",
        json!({"attackers":itself(),"divided":ground,"alsoBlockedBy":flying}),
    );
    let ctx = context(source);
    let w = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &op(step.clone())),
        move |q| match &q.default_on_timeout {
            ChoiceResponse::SubmitObjectSelection { .. } => {
                Some(ChoiceResponse::SubmitObjectSelection { objects: vec![a] })
            }
            _ => None,
        },
    );
    let blocks = |id: ObjectId| {
        let mut w = w.clone();
        let rules = w.live_rules().unwrap();
        w.play.combat.prepare(rules, P2);
        let declaration = [(id, [source].into())].into();
        crate::combat::check_block_declaration(&w, &declaration).is_ok()
    };
    assert_eq!([a, b, c].map(blocks), [true, false, true]);
}

/// REQ-DSL-010. CR 122.1. All counters leave the player and the permanent, and are counted.
#[test]
fn req_dsl_010_all_counters_removed() {
    let (mut w, source) = main_phase();
    for (kind, n) in [("charge", 2), ("+1/+1", 1)] {
        let step =
            json!({"op":"PUT_COUNTERS","objects":itself(),"kind":kind,"count":{"LITERAL":n}});
        run(&mut w, source, step);
    }
    let step = native(
        "native.counters.remove_all",
        json!({"from":itself(),"store":"gone"}),
    );
    run(&mut w, source, step);
    let gone = chosen(&w, source, "gone");
    assert_eq!(gone, Some(crate::memory::ChoiceValue::Number(3)));
    let left = crate::effects::TokenHost::object_counters(&w, source);
    assert!(left.values().all(|n| *n == 0));
}

/// REQ-DSL-010. CR 201.4. A top card that was named goes to the hand, another one to the bottom.
#[test]
fn req_dsl_010_top_cards_named() {
    let (mut w, source) = main_phase();
    // The names that can be chosen are those of the registered cards.
    Arc::make_mut(&mut w.catalog).insert("test.named".into(), defs().remove(0));
    put(&mut w, P1, ZoneKind::Library, "Creature");
    let hand = |w: &World| w.zones.contents(ZoneId::Hand(P1)).len();
    let before = (hand(&w), w.library(P1).len(), w.library(P1)[0]);
    let step = native("native.library.name_top", json!({"players":me()}));
    run(&mut w, source, step);
    let right = hand(&w) == before.0 + 1 && w.library(P1).len() == before.1 - 1;
    let wrong = hand(&w) == before.0 && w.library(P1).len() == before.1;
    assert!(right || wrong);
    assert_ne!(w.library(P1)[0], before.2);
}

/// REQ-DSL-010. CR 612.1. Two permanents exchange their text boxes for a while.
#[test]
fn req_dsl_010_text_boxes_exchanged() {
    let (mut w, source) = main_phase();
    set(&mut w, source, keyword("FLYING"));
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    set(&mut w, other, keyword("TRAMPLE"));
    let step = native(
        "native.text.exchange",
        json!({"objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
            "duration":{"kind":"UNTIL_END_OF_TURN"}}),
    );
    run(&mut w, source, step);
    live(&mut w);
    let of = |w: &World, id| (has(w, id, "FLYING"), has(w, id, "TRAMPLE"));
    assert_eq!(
        (of(&w, source), of(&w, other)),
        ((false, true), (true, false))
    );
    end_turn(&mut w);
    live(&mut w);
    assert_eq!(
        (of(&w, source), of(&w, other)),
        ((true, false), (false, true))
    );
}

/// REQ-LAYER-001. CR 607.2a, 613.1f. The keywords of the cards that the source exiled.
#[test]
fn req_layer_001_keywords_of_linked_cards() {
    let (mut w, source) = main_phase();
    let ability = change(
        "6",
        itself(),
        json!({"op":"GAIN_KEYWORDS","linkId":LINK,"keywords":["FLYING","TRAMPLE"]}),
    );
    set(&mut w, source, ability);
    assert!(!has(&w, source, "FLYING"));
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    set(&mut w, card, keyword("FLYING"));
    link(&mut w, source, vec![card]);
    assert_eq!(
        (has(&w, source, "FLYING"), has(&w, source, "TRAMPLE")),
        (true, false)
    );
}

/// REQ-LAYER-001. CR 607.2a, 613.1d, 613.4b. The size and the types of the last exiled card.
#[test]
fn req_layer_001_size_and_types_of_the_linked_card() {
    let (mut w, source) = main_phase();
    let part = |layer: &str, op: &str, keep: bool| {
        let mut m = json!({"op":op,"linkId":LINK,"cardType":"Creature"});
        if keep {
            m["keep"] = json!(["Shapeshifter"]);
        }
        json!({"type":"CHAR","layer":layer,"affected":itself(),"modification":m})
    };
    let parts = [
        part("7b", "SET_SIZE_OF_LINKED", false),
        part("4", "SET_CREATURE_TYPES_OF_LINKED", true),
    ];
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.like","effects":parts}]),
    );
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    face(&mut w, card).subtypes = vec!["Goblin".into()];
    face(&mut w, card).power = Some(ValueExpressionAST::Literal(7));
    link(&mut w, source, vec![card]);
    let view = InterpEnv::object(&w, source).unwrap();
    assert_eq!((view.power, view.toughness), (Some(7), Some(2)));
    let types: Vec<_> = view.characteristics.subtypes.iter().cloned().collect();
    assert_eq!(types, ["Goblin", "Shapeshifter"]);
}

/// REQ-LAYER-001. CR 613.4c. A shrinking effect stops at a least toughness.
#[test]
fn req_layer_001_least_toughness() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let theirs =
        json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}});
    let shrink = json!({"op":"MODIFY_PT","power":-3,"toughness":-3,"leastToughness":1});
    set(&mut w, source, change("7c", theirs, shrink));
    let view = InterpEnv::object(&w, bear).unwrap();
    assert_eq!((view.power, view.toughness), (Some(-1), Some(1)));
}

/// REQ-DSL-010. CR 611.2a. An effect that lasts until an event happens.
#[test]
fn req_dsl_010_until_an_event() {
    let (mut w, source) = main_phase();
    let until = json!({"kind":"UNTIL_EVENT","event":{"kind":"ROLLED_DIE","subject":me()}});
    let step = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":until,"effects":[
        {"type":"CHAR","layer":"7c","affected":itself(),
         "modification":{"op":"MODIFY_PT","power":3,"toughness":0}}]});
    let base = power(&w, source).unwrap();
    run(&mut w, source, step);
    end_turn(&mut w);
    assert_eq!(power(&w, source), Some(base + 3));
    let roll = json!({"op":"RANDOM_TRIAL","player":me(),"action":"ROLL_DIE","sides":6,
        "count":{"LITERAL":1},"body":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]});
    run(&mut w, source, roll);
    assert_eq!(power(&w, source), Some(base));
}

/// REQ-DSL-010. CR 514.2. This turn and the next one, whoever takes it.
#[test]
fn req_dsl_010_until_the_end_of_the_next_turn() {
    let (mut w, source) = main_phase();
    let law = json!({"type":"RULE","kind":"TARGETING_RULE","keyword":"OTHER",
        "sourceKind":"SPELL_OR_ACTIVATED_ABILITY","target_player":everybody()});
    let step = json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"UNTIL_END_OF_NEXT_TURN"},"effects":[law]});
    run(&mut w, source, step);
    let banned = |w: &World| {
        let mut w = w.clone();
        live(&mut w);
        let req = crate::casting::CastRequest {
            caster: P1,
            object: source,
            kind: crate::casting::CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let target = crate::choice::ChoiceTarget::Player(P2);
        !crate::casting::targeting_allows(&w, &req, source, target)
    };
    let now = w.game.turn().turn_number();
    for (turn, after) in [(now, true), (now + 1, false)] {
        assert!(banned(&w));
        let active = [P2].into();
        w.fire_hooks(crate::effects::TurnEvent::PlayerCleanup { active, turn })
            .unwrap();
        assert_eq!(banned(&w), after);
    }
}

/// REQ-DSL-010. CR 502.3. Only permanents of the type that the player chooses untap.
#[test]
fn req_dsl_010_untap_one_card_type() {
    let (mut w, source) = main_phase();
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let law =
        json!({"kind":"UNTAP_RULE","players":everybody(),"chosenCardType":["Creature","Artifact"]});
    set(&mut w, relic, rule(law));
    let mut choices = ChoiceContext::auto_default();
    let free = w.limit_untaps(P1, &[source, relic], &mut choices).unwrap();
    assert_eq!(free, [source]);
}

/// REQ-CAST-001. CR 116.2d. A player pays to ignore a ban for the turn.
#[test]
fn req_cast_001_ban_that_a_player_pays_to_ignore() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    face(&mut w, card).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
    let law = json!({"kind":"PROHIBITION","players":everybody(),"action":"CAST",
        "ignoreCost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]});
    assert!(!refused("Enchantment", rule(law.clone())));
    set(&mut w, source, rule(law));
    assert!(!offered(&w, P1, card));
    let actions = w.priority_actions(P1);
    let pay = actions.iter().find(|a| {
        matches!(a, ChoiceResponse::SpecialAction { kind, .. } if kind.starts_with("IGNORE_STATIC_EFFECT"))
    });
    let pay = pay.unwrap().clone();
    let before = life(&w, P1);
    let mut w = answered(
        &w,
        move |w, c| w.try_take_action(P1, &pay, c).map(|_| ()),
        |_| None,
    );
    live(&mut w);
    assert_eq!(life(&w, P1), before - 2);
    assert!(offered(&w, P1, card));
}

/// REQ-DSL-010. CR 401.5, 601.3. The live top card, and the known hand, of another player.
#[test]
fn req_dsl_010_cards_in_an_open_zone() {
    let (mut w, source) = main_phase();
    let free = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
    let held = put(&mut w, P2, ZoneKind::Hand, "Sorcery");
    let [top, below] = [0, 1].map(|n| w.library(P2)[n]);
    for id in [held, below, top] {
        face(&mut w, id).mana_cost = free.clone();
        face(&mut w, id).card_types = vec!["Sorcery".into()];
        face(&mut w, id).subtypes = vec![];
    }
    let open = |zone: &str| {
        native(
            "native.play.open_zone",
            json!({"players":{"ref":"EACH_OPPONENT"},"zone":zone,"anyColor":true,
                "duration":{"kind":"UNTIL_END_OF_TURN"}}),
        )
    };
    let mut hand = w.clone();
    run(&mut hand, source, open("HAND"));
    // REQ-CORE-004. A card that the player doesn't know isn't offered.
    assert!(!offered(&hand, P1, held));
    hand.play
        .knowledge
        .reveal_to_all(&hand.zones, held)
        .unwrap();
    live(&mut hand);
    assert!(offered(&hand, P1, held));
    run(&mut w, source, open("LIBRARY_TOP"));
    assert!(offered(&w, P1, top) && !offered(&w, P2, top));
    w.move_card(
        top,
        ZoneKind::Graveyard,
        None,
        crate::events::ZoneChangeCause::Other,
    )
    .unwrap();
    live(&mut w);
    assert!(offered(&w, P1, w.library(P2)[0]));
    end_turn(&mut w);
    live(&mut w);
    assert!(w.play.hooks.grants.is_empty() && w.play.hooks.open_zones.is_empty());
}

/// REQ-DSL-010. CR 113.6b, 611.3a. Permissions that depend on the top card of the library.
#[test]
fn req_dsl_010_permission_for_a_certain_top_card() {
    let looks = json!({"type":"RULE","kind":"ZONE_RULE","action":"LOOK_AT_TOP","zone":"LIBRARY",
        "players":me()});
    let casts = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"LIBRARY",
        "players":me()});
    let test = json!({"pred":"IS_CREATURE"});
    let (mut limited, mut casts_limited) = (looks.clone(), casts.clone());
    limited["topCard"] = test.clone();
    casts_limited["topCard"] = test;
    let on_board =
        json!([{"kind":"STATIC","abilityId":"test.top","effects":[limited,casts_limited]}]);
    assert!(!refused("Enchantment", on_board.clone()));
    let own = json!([{"kind":"STATIC","abilityId":"test.own","functionsIn":["LIBRARY"],
        "effects":[looks,casts]}]);
    assert!(!refused("Creature", own.clone()));
    for (kind, inside) in [("Creature", false), ("Sorcery", false), ("Sorcery", true)] {
        let (mut w, source) = main_phase();
        let top = w.library(P1)[0];
        let def = face(&mut w, top);
        def.card_types = vec![kind.into()];
        def.subtypes = vec![];
        def.mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
        if inside {
            set(&mut w, top, own.clone());
        } else {
            set(&mut w, source, on_board.clone());
        }
        assert_eq!(offered(&w, P1, top), inside || kind == "Creature");
        assert_eq!(
            w.play.knowledge.position_known(&w.zones, P1, P1).is_empty(),
            kind == "Sorcery" && !inside
        );
    }
}

/// REQ-LAYER-001. CR 613.2a, 707.2. A static ability makes its permanent a copy of the chosen one.
#[test]
fn req_layer_001_static_copy_of_the_chosen_object() {
    let (mut w, _) = main_phase();
    let model = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    face(&mut w, model).power = Some(ValueExpressionAST::Literal(6));
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let of = json!({"ref":"REMEMBERED","key":"chosenObject"});
    let copy = change("1a", itself(), json!({"op":"BECOME_COPY","of":of}));
    set(&mut w, bear, copy);
    assert_eq!(power(&w, bear), Some(2));
    let choice = crate::memory::ChoiceValue::Object(model);
    w.memories
        .get_mut_or_default(bear)
        .set_choice("chosenObject", choice);
    live(&mut w);
    assert_eq!(power(&w, bear), Some(6));
}

/// REQ-LAYER-001. CR 613.1c. The full text of the top card of a graveyard, if it is of a type.
#[test]
fn req_layer_001_full_text_of_the_top_of_the_graveyard() {
    let (mut w, source) = main_phase();
    let text = json!({"op":"HAS_FULL_TEXT","of":"GRAVEYARD_TOP","cardType":"Creature"});
    set(&mut w, source, change("3", itself(), text));
    let base = power(&w, source);
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    face(&mut w, card).power = Some(ValueExpressionAST::Literal(6));
    set(&mut w, card, keyword("FLYING"));
    assert_eq!(
        (power(&w, source), has(&w, source, "FLYING")),
        (Some(6), true)
    );
    put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
    assert_eq!(
        (power(&w, source), has(&w, source, "FLYING")),
        (base, false)
    );
}

/// REQ-DSL-010. CR 607.2d, 614.12a. An opponent chooses a second name, and a rule reads it.
#[test]
fn req_dsl_010_name_chosen_by_an_opponent() {
    let choose = |store: &str, who: Value| json!({"op":"CHOOSE","store":store,"choice":{"chooser":who,"kind":"CARD_NAME"}});
    let entry = json!({"kind":"REPLACEMENT","abilityId":"test.names",
        "match":{"event":"ENTERS","affected":itself()},
        "replaceWith":[choose("chosenName", me()),
            choose("chosenName2", json!({"ref":"EACH_OPPONENT"}))]});
    let ban = rule(
        json!({"kind":"PROHIBITION","players":everybody(),"action":"CAST",
        "objects":{"zones":["STACK"]},"ofChoice":"chosenName2"}),
    );
    assert!(!refused("Enchantment", json!([entry, ban[0]])));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    face(&mut w, card).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
    set(&mut w, source, ban);
    assert!(offered(&w, P1, card));
    let name = crate::memory::ChoiceValue::CardName(face(&mut w, card).name.clone());
    w.memories
        .get_mut_or_default(source)
        .set_persistent_choice("chosenName2", name);
    live(&mut w);
    assert!(!offered(&w, P1, card));
}

/// REQ-ING-008. What can't be read is refused, not ignored.
#[test]
fn req_ing_008_malformed_shapes_are_refused() {
    let laws = [
        json!({"kind":"UNTAP_RULE","players":everybody(),"chosenCardType":["Creature"]}),
        json!({"kind":"PROHIBITION","players":everybody(),"action":"CAST","ignoreCost":[]}),
        json!({"kind":"CAST_PERMISSION","players":me(),"action":"CAST","zone":"GRAVEYARD",
            "topCard":{"pred":"IS_CREATURE"}}),
        json!({"kind":"ZONE_RULE","action":"LOOK_AT_TOP","zone":"LIBRARY","players":me(),
            "topCard":3}),
    ];
    for law in laws {
        assert!(refused("Enchantment", rule(law.clone())), "{law}");
    }
    for (layer, m) in [
        ("6", json!({"op":"GAIN_KEYWORDS","linkId":LINK})),
        (
            "6",
            json!({"op":"GAIN_KEYWORDS","linkId":LINK,"keywords":["NOTHING"]}),
        ),
        ("7b", json!({"op":"SET_SIZE_OF_LINKED","linkId":LINK})),
        ("1a", json!({"op":"BECOME_COPY","of":me()})),
        (
            "3",
            json!({"op":"HAS_FULL_TEXT","of":"HAND","cardType":"Creature"}),
        ),
    ] {
        assert!(
            refused("Creature", change(layer, itself(), m.clone())),
            "{m}"
        );
    }
    let (w, source) = main_phase();
    for (id, params) in [
        ("native.choice.note_type", json!({"more":1})),
        ("native.combat.block_piles", json!({"attackers":itself()})),
        ("native.copy.each_other_opponent", json!({})),
        (
            "native.counters.remove_all",
            json!({"from":itself(),"store":"a.b"}),
        ),
        ("native.library.name_top", json!({})),
        ("native.library.search_split", json!({"players":me()})),
        (
            "native.play.open_zone",
            json!({"players":me(),"zone":"EXILE","duration":{"kind":"PERMANENT"}}),
        ),
        ("native.text.exchange", json!({"objects":itself()})),
    ] {
        let mut w = w.clone();
        let step = op(native(id, params));
        let left_out = super::host_tests::left_out(&mut w, |w| {
            w.instruction(&mut ChoiceContext::auto_default(), &context(source), &step)
        });
        assert!(left_out, "{id}");
    }
}
