// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keywords given to cards in other zones and to spells, base sizes, objects without abilities,
//! bans on kinds of abilities and of names, and durations that name their object (REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::actions::ActionHost;
use crate::api::IRulesEngine;
use crate::choice::{
    ChoiceOption, ChoiceOptions, ChoiceResponse, ChoiceSession, ChoiceType, Status,
};
use crate::interp::{EvalContext, InterpEnv, Referent};
use fineprint_dsl::ability::RuleKind;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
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

fn of_zone(zone: &str) -> Value {
    json!({"zones":[zone],"pred":"OWNED_BY","player":me()})
}

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
}

fn keyword(affected: Value, name: &str, params: Value) -> Value {
    let mut m = json!({"op":"ADD_KEYWORD","keyword":name});
    if !params.is_null() {
        m["params"] = params;
    }
    change("6", affected, m)
}

fn cost() -> Value {
    json!({"cost":{"cost":"PAY_MANA","mana":"{0}"}})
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

/// REQ-CAST-002. CR 702.81a, 702.133a. Cards in a graveyard are cast with a keyword given to them.
#[test]
fn req_cast_002_retrace_and_jump_start_given_in_a_graveyard() {
    for name in ["RETRACE", "JUMP_START"] {
        let (mut w, source) = main_phase();
        let card = put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
        face(&mut w, card).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
        put(&mut w, P1, ZoneKind::Hand, "Land");
        live(&mut w);
        let cast = |w: &World| {
            let casts = w.cast_candidates(P1);
            casts.iter().any(|c| c.object == card)
        };
        assert!(!cast(&w), "{name}");
        set(
            &mut w,
            source,
            keyword(of_zone("GRAVEYARD"), name, Value::Null),
        );
        assert!(cast(&w), "{name}");
    }
}

/// REQ-LAYER-001. CR 113.6, 702.52a, 702.76a, 702.88a. The zone in which a given keyword works.
#[test]
fn req_layer_001_keywords_given_where_they_work() {
    for (zone, kind, name, params) in [
        ("GRAVEYARD", ZoneKind::Graveyard, "DREDGE", json!({"n":2})),
        ("STACK", ZoneKind::Stack, "REBOUND", Value::Null),
        ("GRAVEYARD", ZoneKind::Graveyard, "PROWL", cost()),
        ("EXILE", ZoneKind::Exile, "PROWL", cost()),
        ("HAND", ZoneKind::Hand, "MIRACLE", cost()),
    ] {
        let (mut w, source) = main_phase();
        let card = put(&mut w, P1, kind, "Sorcery");
        let has = |w: &World| !w.granted_keywords(card, &[name]).is_empty();
        assert!(!has(&w), "{name}");
        let given = keyword(of_zone(zone), name, params);
        assert!(!refused("Enchantment", given.clone()), "{name}");
        set(&mut w, source, given);
        assert!(has(&w), "{name} {zone}");
    }
}

/// REQ-EVENT-001. CR 702.94a. A card with a given miracle may be revealed as the turn's first draw.
#[test]
fn req_event_001_given_miracle_offers_the_reveal() {
    let (mut w, source) = main_phase();
    w.play.reveal_offers = true;
    let draw = |w: &World| {
        let mut asked = 0;
        answered(
            w,
            move |w, c| {
                let ctx = super::environment::context(P1, source);
                let draw = json!({"op":"DRAW","player":me(),"count":{"LITERAL":1}});
                w.instruction(c, &ctx, &op(draw))
            },
            |q| {
                // The question itself comes for every card, so that it tells nothing.
                asked += usize::from(
                    q.choice_type == ChoiceType::ChooseOptionalTrigger
                        && matches!(&q.options, ChoiceOptions::Enumerated(options)
                            if options.contains(&ChoiceOption::Yes)),
                );
                None
            },
        );
        asked
    };
    assert_eq!(draw(&w), 0);
    set(&mut w, source, keyword(of_zone("HAND"), "MIRACLE", cost()));
    w.play.reveal_offers = true;
    assert_eq!(draw(&w), 1);
}

/// REQ-DSL-010. CR 120.3, 702.15b. A spell with a given lifelink gains its player life.
#[test]
fn req_dsl_010_spells_with_lifelink() {
    let (mut w, source) = main_phase();
    let spell = put(&mut w, P1, ZoneKind::Stack, "Sorcery");
    let hit = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
        "recipients":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":3}});
    let mut plain = w.clone();
    run(&mut plain, spell, hit.clone());
    assert_eq!((life(&plain, P1), life(&plain, P2)), (20, 17));
    set(
        &mut w,
        source,
        keyword(
            json!({"zones":["STACK"],"pred":"CONTROLLED_BY","player":me()}),
            "LIFELINK",
            Value::Null,
        ),
    );
    run(&mut w, spell, hit);
    assert_eq!((life(&w, P1), life(&w, P2)), (23, 17));
}

/// REQ-LAYER-001. CR 613.1f. Creatures without abilities are known once layer 6 has been applied.
#[test]
fn req_layer_001_objects_without_abilities() {
    let bare = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}},{"pred":"NO_ABILITIES"}]});
    let bonus = change(
        "7c",
        bare.clone(),
        json!({"op":"MODIFY_PT","power":2,"toughness":2}),
    );
    assert!(!refused("Enchantment", bonus.clone()));
    assert!(refused("Enchantment", keyword(bare, "FLYING", Value::Null)));
    let (mut w, source) = main_phase();
    let [plain, able] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    set(
        &mut w,
        able,
        json!([{"kind":"KEYWORD","abilityId":"test.k","keyword":"FLYING"}]),
    );
    set(&mut w, source, bonus);
    assert_eq!((power(&w, plain), power(&w, able)), (Some(4), Some(2)));
}

/// REQ-DSL-003. CR 608.2h, 613.4b. Base power leaves out counters, also after the object has gone.
#[test]
fn req_dsl_003_base_power_live_and_last_known() {
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let ctx = named(bear)(source);
    let counters = json!({"op":"PUT_COUNTERS","objects":it(),"kind":"+1/+1",
        "count":{"LITERAL":3}});
    run_as(&mut w, &ctx, counters);
    assert_eq!(power(&w, bear), Some(5));
    let read = json!({"ATTR":{"ref":"BOUND","var":"$it","attr":"BASE_POWER"}});
    round_trip(&gain(read.clone()));
    run_as(&mut w, &ctx, gain(read.clone()));
    assert_eq!(life(&w, P1), 22);
    let small = json!({"zones":["BATTLEFIELD"],"pred":"BASE_POWER","cmp":"LE",
        "value":{"LITERAL":2}});
    let small = serde_json::from_value(small).unwrap();
    let found = crate::interp::select_objects(&w, &ctx, &small).unwrap();
    assert!(found.items.contains(&bear));
    run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":it()}));
    assert!(w.zones.object(bear).is_none());
    run_as(&mut w, &ctx, gain(read));
    assert_eq!(life(&w, P1), 24);
    unreadable(gain(json!({"ATTR":{"ref":"SELF","attr":"BASE_SIZE"}})));
    unreadable(gain(
        json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"BASE_POWER"}}),
    ));
}

/// REQ-CAST-002. CR 601.3, 606.2. A rule can ban the activation of loyalty abilities alone.
#[test]
fn req_cast_002_ban_on_a_kind_of_activation() {
    let ban = |action: &str, kind: Value| {
        rule(
            json!({"type":"RULE","kind":"PROHIBITION","action":action,"activationKeyword":kind,
            "players":{"players":"ALL_PLAYERS"}}),
        )
    };
    let loyalty = ban("ACTIVATE", json!("LOYALTY"));
    assert!(!refused("Enchantment", loyalty.clone()));
    assert!(refused("Enchantment", ban("CAST", json!("LOYALTY"))));
    assert!(refused("Enchantment", ban("ACTIVATE", json!(7))));
    let (mut w, source) = main_phase();
    set(&mut w, source, loyalty);
    let banned = |kind: &'static str| {
        crate::actions::activation_prohibition(
            &w.play.rules,
            P2,
            fineprint_dsl::expr::Zone::Battlefield,
            source,
            false,
            |k| k == kind,
            || false,
            |_| true,
        )
        .is_some()
    };
    assert!(banned("LOYALTY"));
    assert!(!banned("EQUIP"));
}

/// REQ-LAYER-003. CR 601.3, 608.2h. A ban on spells named like a permanent that has gone.
#[test]
fn req_layer_003_ban_on_the_name_of_a_departed_object() {
    let (mut w, source) = main_phase();
    let gone = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let [twin, other] = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Hand, "Creature"));
    for (id, name) in [
        (gone, "test.twin"),
        (twin, "test.twin"),
        (other, "test.odd"),
    ] {
        face(&mut w, id).name = name.into();
    }
    live(&mut w);
    let ctx = named(gone)(source);
    run_as(&mut w, &ctx, json!({"op":"DESTROY","objects":it()}));
    let ban = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"RULE","kind":"PROHIBITION","action":"CAST",
            "players":{"ref":"EACH_OPPONENT"},
            "objects":{"zones":["STACK"],"pred":"SHARES","attr":"NAME","with":it()}}]});
    run_as(&mut w, &ctx, ban);
    w.refresh_rules().unwrap();
    let banned = |card: ObjectId| {
        w.play
            .rules
            .applying(RuleKind::Prohibition, P2)
            .any(|e| w.prohibition_covers(e, P2, card, Some((0, "NORMAL"))))
    };
    assert!(banned(twin));
    assert!(!banned(other));
}

/// REQ-DSL-011. CR 122.1. How many kinds of counters there are among permanents.
#[test]
fn req_dsl_011_kinds_of_counters_are_counted() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    for (id, kind) in [(source, "charge"), (source, "quest"), (other, "quest")] {
        run(
            &mut w,
            id,
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,
                "count":{"LITERAL":2}}),
        );
    }
    let kinds = gain(json!({"DISTINCT":{"attr":"COUNTER_KIND","selector":mine()}}));
    round_trip(&kinds);
    run(&mut w, source, kinds);
    assert_eq!(life(&w, P1), 22);
}

/// REQ-LAYER-001. CR 205.1a, 205.3m. Losing the creature types keeps the other subtypes.
#[test]
fn req_layer_001_loses_all_creature_types() {
    let gone = |types: Value| {
        change(
            "4",
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}),
            json!({"op":"SET_TYPES","creatureTypes":types}),
        )
    };
    assert!(!refused("Enchantment", gone(json!([]))));
    assert!(refused("Enchantment", gone(json!(["Bear"]))));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let f = face(&mut w, bear);
    f.card_types = vec!["Artifact".into(), "Creature".into()];
    f.subtypes = vec!["Equipment".into(), "Bear".into()];
    set(&mut w, source, gone(json!([])));
    let view = InterpEnv::object(&w, bear).unwrap();
    let left: Vec<_> = view.characteristics.subtypes.iter().cloned().collect();
    assert_eq!(left, ["Equipment"]);
}

/// REQ-LAYER-001. CR 113.6, 205.1b. A fixed subtype can be added to cards of a graveyard.
#[test]
fn req_layer_001_subtype_added_in_a_graveyard() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let added = change(
        "4",
        of_zone("GRAVEYARD"),
        json!({"op":"ADD_TYPES","subtypes":["Zombie"]}),
    );
    assert!(!refused("Enchantment", added.clone()));
    set(&mut w, source, added);
    let view = InterpEnv::object(&w, card).unwrap();
    assert!(view.characteristics.subtypes.contains("Zombie"));
}

/// REQ-DSL-015. CR 611.2b. A duration has to say whose counter or whose state it asks about.
#[test]
fn req_dsl_015_duration_names_its_object() {
    let lasting = |predicate: Value| {
        json!([{"kind":"ACTIVATED","abilityId":"test.lasting",
            "cost":[{"cost":"PAY_MANA","mana":"{0}"}],
            "effect":[{"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"FOR_AS_LONG_AS","predicate":predicate},
                "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                    "modification":{"op":"ADD_KEYWORD","keyword":"FLYING"}}]}]}])
    };
    assert!(refused(
        "Artifact",
        lasting(json!({"pred":"HAS_COUNTER","kind":"charge"}))
    ));
    assert!(refused("Artifact", lasting(json!({"pred":"TAPPED"}))));
    let of_source = json!({"op":"AND","conditions":[{"pred":"SAME_AS","ref":"SELF"},
        {"pred":"HAS_COUNTER","kind":"charge"}],"zones":["BATTLEFIELD"]});
    assert!(!refused(
        "Artifact",
        lasting(
            json!({"pred":"COMPARE","lhs":{"COUNT":of_source},"cmp":"GE",
            "rhs":{"LITERAL":1}})
        )
    ));
}

/// REQ-EVENT-001. CR 614.1a, 615.1. Prevention that a player may decline can't be written yet.
#[test]
fn req_event_001_optional_prevention_is_refused() {
    let prevent = |optional: bool| {
        let mut a = json!({"kind":"REPLACEMENT","abilityId":"test.prevent",
            "match":{"event":"DAMAGE_DEALT","affected":me()},
            "replaceWith":[{"op":"PREVENT","amount":{"LITERAL":1}}]});
        if optional {
            a["optional"] = json!(true);
        }
        json!([a])
    };
    assert!(!refused("Enchantment", prevent(false)));
    assert!(refused("Enchantment", prevent(true)));
}

/// REQ-CAST-002. CR 605.1a. Conditions about the player are public, so a mana ability may ask them.
#[test]
fn req_cast_002_mana_ability_conditions_about_the_player() {
    let test = |lhs: Value, rhs: i64| -> PredicateAST {
        let v = json!({"pred":"COMPARE","lhs":lhs,"cmp":"GE","rhs":{"LITERAL":rhs}});
        serde_json::from_value(v).unwrap()
    };
    for key in [
        "controller.completedDungeon",
        "controller.attackedOpponents",
    ] {
        assert!(World::mana_guard(&test(json!({"MEMORY":key}), 1)), "{key}");
    }
    assert!(!World::mana_guard(&test(json!({"MEMORY":"local.any"}), 1)));
}

/// REQ-DSL-015. CR 123.3. The different vowels of a name sticker, in any case.
#[test]
fn req_dsl_015_vowels_of_a_name_sticker() {
    use super::stickers::unique_vowels;
    assert_eq!(unique_vowels("Aa Test yes"), 3);
    assert_eq!(unique_vowels("Hmm"), 0);
}

/// REQ-CAST-002. CR 608.2c. An effect can prepare another permanent than its source.
#[test]
fn req_cast_002_prepares_a_named_creature() {
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let card = w.zones.object(other).unwrap().card;
    let d = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
    d.layout = LayoutBehavior::Preparation;
    let mut back = d.faces[0].clone();
    back.name = "test.prepare".into();
    back.card_types = vec!["Instant".into()];
    back.face_kind = FaceKind::PrepareSpell;
    (back.power, back.toughness) = (None, None);
    d.faces.push(back);
    live(&mut w);
    let ctx = named(other)(source);
    let prepared = |w: &World, id| {
        let kind = crate::layouts::PREPARED_DESIGNATION;
        w.permanents.get(id).unwrap().designation(kind).is_some()
    };
    let step = json!({"op":"SET_DESIGNATION","kind":"prepared","value":true,"to":it()});
    run_as(&mut w, &ctx, step);
    assert!(prepared(&w, other) && !prepared(&w, source));
}
