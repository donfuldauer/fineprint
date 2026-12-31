// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Sectors, stored die results, X paid with one of two colors, colors among cards in a hand, noted
//! creature types, changed owners, copies in place of tokens, exchanged die results, and
//! protections taken over from another card (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, PayState};
use crate::choice::{ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv, Referent, eval_value};
use crate::mana::ManaType;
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

fn power(w: &World, id: ObjectId) -> Option<i64> {
    InterpEnv::object(w, id).unwrap().power
}

fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    eval_value(w, &super::environment::context(P1, source), &v).unwrap()
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// The words that `q` offers, and the answer that picks `word`.
fn words(q: &crate::choice::PendingChoiceRequest) -> Vec<String> {
    match &q.payload {
        crate::choice::ChoicePayload::ChooseOptionOrValue {
            allowed: crate::choice::AllowedValues::Texts(words),
            ..
        } => words.clone(),
        _ => vec![],
    }
}

fn say(word: &str) -> Option<ChoiceResponse> {
    Some(ChoiceResponse::SubmitChoiceValue {
        value: crate::choice::ChoiceValue::Text(word.into()),
    })
}

fn step(
    source: ObjectId,
    v: Value,
) -> impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    let step = op(v);
    move |w, c| w.instruction(c, &super::environment::context(P1, source), &step)
}

fn triggered(effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.enters",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[effect]}])
}

/// REQ-TURN-002. CR 702.158. Creatures of a sector are found by it.
#[test]
fn req_turn_002_creatures_in_a_sector() {
    let (mut w, source) = main_phase();
    let near = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let far = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    for (id, sector) in [(near, "alpha"), (far, "beta")] {
        let sector = crate::state::DesignationValue::Text(sector.into());
        w.permanents.set_designation(id, "sector", sector).unwrap();
    }
    live(&mut w);
    let inside = |sector: &str| {
        json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"HAS_DESIGNATION","kind":sector}]})
    };
    let rules: Vec<Value> = ["SECTOR_ALPHA", "SECTOR_BETA", "SECTOR_GAMMA"]
        .iter()
        .map(|sector| {
            json!({"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":inside(sector),
                "blockers":{"zones":["BATTLEFIELD"],"op":"NOT",
                    "condition":{"pred":"HAS_DESIGNATION","kind":sector}}})
        })
        .collect();
    let bounds = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":rules});
    assert!(!refused("Enchantment", triggered(bounds.clone())));
    run(&mut w, source, bounds);
    run(
        &mut w,
        source,
        json!({"op":"DESTROY","objects":inside("SECTOR_ALPHA")}),
    );
    assert!(w.zones.object(near).is_none());
    assert!(w.zones.object(far).is_some());
}

/// REQ-DSL-010. CR 706.3. Results stay on a permanent, which counts the most of one value.
#[test]
fn req_dsl_010_stored_die_results() {
    let (mut w, source) = main_phase();
    let most = (2..=6).fold(
        json!({"MEMORY":"stored.1"}),
        |most, n| json!({"MATH":{"op":"MAX","lhs":most,"rhs":{"MEMORY":format!("stored.{n}")}}}),
    );
    let grows = json!({"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
        "modification":{"op":"MODIFY_PT","power":most.clone(),"toughness":most.clone()}});
    assert!(!refused("Creature", rule(grows.clone())));
    let before = power(&w, source).unwrap();
    set(&mut w, source, rule(grows));
    assert_eq!(power(&w, source), Some(before));
    let store: Vec<Value> = (1..=6)
        .map(|n| {
            json!({"op":"REMEMBER","key":format!("stored.{n}"),"into":"MEMORY",
                "value":{"MEMORY":format!("trial.count.{n}")}})
        })
        .collect();
    let roll = json!({"op":"RANDOM_TRIAL","player":me(),"action":"ROLL_DIE","sides":6,
        "count":{"LITERAL":5},"modifier":{"LITERAL":0},"body":store});
    assert!(!refused("Creature", triggered(roll.clone())));
    run(&mut w, source, roll);
    let stored = |n: u32| value(&w, source, json!({"MEMORY":format!("stored.{n}")}));
    assert_eq!((1..=6).map(stored).sum::<i64>(), 5);
    assert_eq!(power(&w, source), Some(before + value(&w, source, most)));
}

/// REQ-CAST-001. CR 107.3a, 601.2b. Mana of two colors, and no other, pays for X.
#[test]
fn req_cast_001_two_colors_pay_for_x() {
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    face(&mut w, card).mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{X}{R}").unwrap());
    let from = w.permanents.ids()[0];
    let kinds = [
        ManaType::Red,
        ManaType::Red,
        ManaType::Black,
        ManaType::Green,
    ];
    for kind in kinds {
        w.mana_pool_mut(P1)
            .add(crate::mana::ManaUnit::new(kind, from));
    }
    let request = CastRequest {
        caster: P1,
        object: card,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let mut with = |least: u64, only: &str| {
        face(&mut w, card).abilities = serde_json::from_value(json!([{"kind":"STATIC",
            "abilityId":"test.x","functionsIn":["STACK"],"effects":[{"type":"RULE",
            "kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},
            "xMin":least,"xOnly":only}]}]))
        .unwrap();
        live(&mut w);
        let offered = w.priority_actions(P1).iter().any(|action| {
            matches!(action, ChoiceResponse::InitiateCast { object, .. } if *object == card)
        });
        (offered, w.cost_spec(&request, &[]).symbol_slots.len())
    };
    assert_eq!(with(2, "BR"), (true, 1));
    assert!(!with(3, "BR").0, "green mana doesn't pay for X");
    assert!(!with(2, "B").0);
    assert_eq!(with(1, "B"), (true, 0));
}

/// REQ-DSL-011. CR 105.2. Colors are chosen among those of cards that nobody else sees.
#[test]
fn req_dsl_011_colors_among_cards_in_hand() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    face(&mut w, card).mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{U}{G}").unwrap());
    live(&mut w);
    let choice = json!({"kind":"COLOR","chooser":me(),"min":{"LITERAL":0},"max":{"LITERAL":2},
        "candidates":{"SELECTOR":{"zones":["HAND"],"pred":"OWNED_BY","player":me()}}});
    let entry = json!([{"kind":"REPLACEMENT","abilityId":"test.colors",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"CHOOSE","store":"chosenColor","choice":choice}]}]);
    assert!(!refused("Land", entry));
    let store = step(
        source,
        native(
            "native.choice.store",
            json!({"store":"chosenColor","choice":choice}),
        ),
    );
    let mut asked = vec![];
    let w = answered(&w, store, |q| {
        assert!(q.hidden);
        asked.push(words(q));
        say(if asked.len() == 1 { "G" } else { "NONE" })
    });
    assert_eq!(asked, [vec!["NONE", "U", "G"], vec!["NONE", "U"]]);
    let memory = w.memories.get(source).unwrap();
    assert_eq!(memory.choice("chosenColor").unwrap().word(), Some("G"));
    assert!(memory.choice("chosenColor2").is_none());
}

/// REQ-DSL-010. CR 205.3m, 702.16a. Creature types are noted once each, counted, and protected from.
#[test]
fn req_dsl_010_noted_creature_types() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    face(&mut w, other).subtypes = vec!["Frog".into(), "Wizard".into()];
    let shield = rule(json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
        "modification":{"op":"ADD_KEYWORD","keyword":"PROTECTION",
            "params":{"from":[{"pred":"HAS_SUBTYPE","value":{"textToken":"notedType"}}]}}}));
    assert!(!refused("Creature", shield.clone()));
    set(&mut w, source, shield);
    let theirs = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Frog"}});
    let note = native("native.note.creature_type", json!({"objects":theirs}));
    assert!(!refused("Artifact", triggered(note.clone())));
    let noted = json!({"ATTR":{"ref":"SELF","attr":"NOTED_TYPES"}});
    for count in [1, 2, 2] {
        run(&mut w, source, note.clone());
        assert_eq!(value(&w, source, noted.clone()), count);
    }
    let own = InterpEnv::object(&w, source)
        .unwrap()
        .characteristics
        .abilities;
    let text = serde_json::to_string(&own).unwrap();
    assert!(text.contains("Frog") && text.contains("Wizard"), "{text}");
}

/// REQ-DSL-010. CR 108.3, 400.3. Two cards change their owners for good.
#[test]
fn req_dsl_010_cards_change_owners() {
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Hand, "Creature");
    let mine = put(&mut w, P1, ZoneKind::Graveyard, "Artifact");
    let cards = [theirs, mine].map(|id| w.zones.object(id).unwrap().card);
    let ctx = {
        let mut ctx = super::environment::context(P1, source);
        ctx.bindings
            .insert("$card".into(), vec![Referent::Object(theirs)]);
        ctx.bindings
            .insert("$own".into(), vec![Referent::Object(mine)]);
        ctx.bindings
            .insert("$them".into(), vec![Referent::Player(P2)]);
        ctx
    };
    let bound = |var: &str| json!({"ref":"BOUND","var":var});
    let swap = |first: Value| {
        native(
            "native.card.change_owner",
            json!({"cards":[
            {"card":first,"owner":me(),"to":"HAND"},
            {"card":bound("$own"),"owner":bound("$them"),"to":"GRAVEYARD"}]}),
        )
    };
    // Without one of the cards nothing happens.
    run_as(&mut w, &ctx, swap(bound("$gone")));
    assert_eq!(w.zones.object(mine).unwrap().owner, P1);
    run_as(&mut w, &ctx, swap(bound("$card")));
    let at = |card| {
        let id = w.zones.object_of_card(card).unwrap();
        let o = w.zones.object(id).unwrap();
        (o.owner, o.zone)
    };
    assert_eq!(at(cards[0]), (P1, ZoneId::Hand(P1)));
    assert_eq!(at(cards[1]), (P2, ZoneId::Graveyard(P2)));
}

/// REQ-EVENT-002. CR 614.1a, 707.2. The first tokens of a turn can be copies of a creature.
#[test]
fn req_event_002_tokens_become_copies_of_the_host() {
    let (mut w, _) = main_phase();
    let host = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let gear = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    face(&mut w, host).name = "test.host".into();
    face(&mut w, gear).subtypes = vec!["Equipment".into()];
    let copies = json!([{"kind":"REPLACEMENT","abilityId":"test.copies","optional":true,
        "match":{"event":"TOKEN_CREATED","affected":me(),
            "filters":{"replaceToken":true,"firstThisTurn":true}},
        "replaceWith":[{"op":"INSTEAD","instructions":[
            {"op":"CREATE_COPY_TOKEN","of":{"ref":"EQUIPPED"},"count":{"LITERAL":1}}]}]}]);
    assert!(!refused("Artifact", copies.clone()));
    set(&mut w, gear, copies);
    w.permanents
        .attach(gear, crate::permanent::AttachTarget::Permanent(host))
        .unwrap();
    live(&mut w);
    let make = json!({"op":"CREATE_TOKEN","count":{"LITERAL":2},
        "inline":{"cardTypes":["Creature"],"power":1,"toughness":1}});
    let named = |w: &World| {
        let ids = w.permanents.ids().into_iter();
        ids.filter(|id| {
            let view = InterpEnv::object(w, *id).unwrap();
            view.characteristics.names.contains("test.host")
        })
        .count()
    };
    let yes = |q: &crate::choice::PendingChoiceRequest| {
        (q.default_on_timeout == ChoiceResponse::No).then_some(ChoiceResponse::Yes)
    };
    let w = answered(&w, step(gear, make.clone()), yes);
    assert_eq!(named(&w), 3);
    let w = answered(&w, step(gear, make), yes);
    assert_eq!(named(&w), 3, "only the first time in the turn");
}

/// REQ-EVENT-002. CR 614.1a, 706.3. A die result changes places with a base power.
#[test]
fn req_event_002_a_result_is_exchanged_with_a_size() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    face(&mut w, bear).power = Some(ValueExpressionAST::Literal(9));
    let swaps = json!([{"kind":"REPLACEMENT","abilityId":"test.swap","optional":true,
        "match":{"event":"ROLLED_DIE","affected":me(),"filters":{"sides":6}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"exchangeResult":"BASE_SIZE"}}]}]);
    assert!(!refused("Creature", swaps.clone()));
    set(&mut w, bear, swaps);
    let before = life(&w, P1);
    let roll = |sides: u32| {
        json!({"op":"RANDOM_TRIAL","player":me(),"action":"ROLL_DIE","sides":sides,
            "modifier":{"LITERAL":0},"body":[
                {"op":"GAIN_LIFE","player":me(),"amount":{"MEMORY":"trial.result"}}]})
    };
    let mut natural = 0;
    let after = answered(&w, step(source, roll(6)), |q| {
        let word = words(q)
            .into_iter()
            .find(|word| word.starts_with("POWER "))?;
        natural = word["POWER ".len()..].parse().unwrap();
        say(&word)
    });
    assert!((1..=6).contains(&natural));
    assert_eq!(life(&after, P1), before + 9);
    assert_eq!(power(&after, bear), Some(natural));
    answered(&w, step(source, roll(20)), |q| {
        assert!(words(q).is_empty(), "only six-sided dice");
        None
    });
}

/// REQ-FMT-004. CR 702.16a. A card takes over the protections of another one for good.
#[test]
fn req_fmt_004_protections_of_another_card() {
    let (mut w, source) = main_phase();
    w.format = Arc::new(crate::format::digital_1::preset());
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let shield = json!([{"kind":"KEYWORD","abilityId":"test.shield","keyword":"PROTECTION",
        "params":{"from":[{"pred":"HAS_COLOR","value":{"name":"red"}}]}}]);
    set(&mut w, other, shield);
    let gain = json!({"kind":"PERPETUAL","objects":{"ref":"SELF"},"power":0,"toughness":0,
        "protectionOf":{"zones":["BATTLEFIELD"],"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}});
    run(&mut w, source, native("native.digital", gain));
    let own = InterpEnv::object(&w, source)
        .unwrap()
        .characteristics
        .abilities;
    assert!(serde_json::to_string(&own).unwrap().contains("PROTECTION"));
}

/// REQ-MEM-001. CR 400.7d. A permanent knows the creature type chosen for the spell it was.
#[test]
fn req_mem_001_the_type_chosen_for_a_spell_stays() {
    use crate::memory::ChoiceValue as Stored;
    let (mut w, _) = main_phase();
    let spell = put(&mut w, P1, ZoneKind::Stack, "Creature");
    w.memories
        .get_mut_or_default(spell)
        .set_choice("chosenType", Stored::CreatureType("Frog".into()));
    let moved = w
        .zones
        .move_object(&mut w.ids, spell, MoveRequest::new(ZoneKind::Battlefield))
        .unwrap();
    w.memories.apply_zone_change(&moved);
    let memory = w.memories.get(moved.new).unwrap();
    assert_eq!(memory.choice("chosenType").unwrap().word(), Some("Frog"));
}

/// REQ-DSL-010. CR 702.16a. Shapes that were possible before: protection from odd or even mana
/// values by a chosen word, and a trigger for spells that aren't from the starting deck.
#[test]
fn req_dsl_010_shapes_without_new_members() {
    let parity = |rest: i64, word: &str| {
        let mana = json!({"ATTR":{"ref":"AFFECTED","attr":"MANA_VALUE"}});
        let half = json!({"MATH":{"op":"DIV_FLOOR","lhs":mana,"rhs":{"LITERAL":2}}});
        let twice = json!({"MATH":{"op":"MUL","lhs":half,"rhs":{"LITERAL":2}}});
        json!({"kind":"STATIC","abilityId":format!("test.{word}"),
            "condition":{"pred":"TEXT_TOKEN_MATCH","textToken":"chosenWord","value":word},
            "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_KEYWORD","keyword":"PROTECTION","params":{"from":[
                    {"pred":"MANA_VALUE","cmp":"EQ","value":{"MATH":{"op":"ADD","lhs":twice,
                        "rhs":{"LITERAL":rest}}}}]}}}]})
    };
    assert!(!refused(
        "Creature",
        json!([parity(1, "Odd"), parity(0, "Even")])
    ));
    let cast = json!([{"kind":"TRIGGERED","abilityId":"test.cast",
        "trigger":{"mode":"EVENT","event":{"kind":"CAST","subject":{"op":"AND","conditions":[
            {"pred":"CONTROLLED_BY","player":me()},
            {"op":"NOT","condition":{"pred":"HAS_DESIGNATION","kind":"STARTING_DECK"}}]}}},
        "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}]);
    assert!(!refused("Creature", cast));
}

/// REQ-ING-008. Shapes that play can't follow are refused.
#[test]
fn req_ing_008_malformed_kept_shapes() {
    let copies = |filters: Value, optional: bool| {
        json!([{"kind":"REPLACEMENT","abilityId":"test.copies","optional":optional,
            "match":{"event":"TOKEN_CREATED","affected":me(),"filters":filters},
            "replaceWith":[{"op":"INSTEAD","instructions":[
                {"op":"CREATE_COPY_TOKEN","of":{"ref":"EQUIPPED"},"count":{"LITERAL":1}}]}]}])
    };
    let swaps = |optional: bool, filters: Value, with: &str| {
        json!([{"kind":"REPLACEMENT","abilityId":"test.swap","optional":optional,
            "match":{"event":"ROLLED_DIE","affected":me(),"filters":filters},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"exchangeResult":with}}]}])
    };
    let x = |only: &str| {
        json!([{"kind":"STATIC","abilityId":"test.x","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},
             "xOnly":only}]}])
    };
    let colors = |max: i64, hidden: bool| {
        json!([{"kind":"REPLACEMENT","abilityId":"test.colors",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"CHOOSE","store":"chosenColor","choice":{"kind":"COLOR",
                "chooser":me(),"hidden":hidden,"max":{"LITERAL":max},
                "candidates":{"SELECTOR":{"zones":["HAND"]}}}}]}])
    };
    for bad in [
        copies(json!({"extraToken":true}), true),
        copies(json!({"replaceToken":true,"firstThisTurn":2}), true),
        swaps(false, json!({"sides":6}), "BASE_SIZE"),
        swaps(true, json!({"natural":6}), "BASE_SIZE"),
        swaps(true, json!({"sides":6}), "POWER"),
        x("BB"),
        x("BRG"),
        x(""),
        colors(3, false),
        colors(2, true),
    ] {
        assert!(refused("Creature", bad.clone()), "{bad}");
    }
}
