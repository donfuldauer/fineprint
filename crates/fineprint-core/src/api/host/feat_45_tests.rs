// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Details of events, rules about triggers and replaced events (REQ-EVENT-001, REQ-EVENT-002,
//! REQ-DSL-010). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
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

fn one() -> Value {
    json!({"LITERAL":1})
}

fn draw(count: Value) -> Value {
    json!({"op":"DRAW","player":me(),"count":count})
}

/// A triggered ability on `event` that gains 1 life.
fn watch(event: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT","event":event},
        "effect":[gain(one())]}])
}

fn replaces(event: &str, affected: Value, filters: Value, with: Value) -> Value {
    json!([{"kind":"REPLACEMENT","abilityId":"test.instead",
        "match":{"event":event,"affected":affected,"filters":filters},"replaceWith":with}])
}

fn law(rule: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.law","effects":[rule]}])
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

/// How often the abilities trigger in what `f` does.
fn hears(w: &mut World, f: impl FnOnce(&mut World)) -> usize {
    let before = w.play.waiting.len();
    f(w);
    w.play.waiting.len() - before
}

fn accept(card_type: &str, good: &[Value], bad: &[Value]) {
    for abilities in good {
        assert!(!refused(card_type, abilities.clone()), "{abilities}");
    }
    for abilities in bad {
        assert!(refused(card_type, abilities.clone()), "{abilities}");
    }
}

/// REQ-EVENT-002. CR 601.2i. What a trigger can ask about a spell as it was cast.
#[test]
fn req_event_002_details_of_a_cast_spell() {
    let counted = |field: &str| {
        json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
            "event":{"kind":"CAST","subject":me(),"bind":{field:"$eventAmount"}}},
            "effect":[draw(json!({"MEMORY":"event.amount"}))]}])
    };
    let asks = |filters: Value| watch(json!({"kind":"CAST","subject":me(),"filters":filters}));
    accept(
        "Enchantment",
        &[
            counted("targetCount"),
            counted("modeCount"),
            counted("kickCount"),
            counted("earlierInstantsAndSorceries"),
            counted("ownEarlierInstantsAndSorceries"),
            asks(json!({"hasTargets":true,"modal":false,"putIntoHandThisTurn":true})),
        ],
        &[
            asks(json!({"hasTargets":1})),
            watch(json!({"kind":"DRAWN","subject":me(),"filters":{"putIntoHandThisTurn":true}})),
        ],
    );
}

/// REQ-EVENT-002. CR 715.2d, 702.134a. The final chapter ability of a Saga, and mentoring.
#[test]
fn req_event_002_resolved_chapters_and_keywords() {
    accept(
        "Enchantment",
        &[
            watch(json!({"kind":"RESOLVED","subject":{"zones":["BATTLEFIELD"],
                "pred":"CONTROLLED_BY","player":me()},"filters":{"finalChapter":true}})),
            watch(
                json!({"kind":"TRIGGERED","subject":{"zones":["BATTLEFIELD"],
                "pred":"CONTROLLED_BY","player":me()},"filters":{"finalChapter":true}}),
            ),
            watch(json!({"kind":"RESOLVED","subject":creatures(),
                "filters":{"keyword":"MENTOR"},"bind":{"target":"$mentored"}})),
        ],
        &[
            watch(json!({"kind":"RESOLVED","subject":creatures(),"filters":{"finalChapter":1}})),
            watch(json!({"kind":"CAST","subject":me(),"filters":{"finalChapter":true}})),
        ],
    );
}

/// REQ-EVENT-002. CR 115.1. The source and the keyword of the ability that targets.
#[test]
fn req_event_002_the_ability_that_targets() {
    let asks = |kind: &str, filters: Value| {
        watch(json!({"kind":kind,"subject":creatures(),"filters":filters}))
    };
    let land = json!({"pred":"HAS_CARD_TYPE","value":{"name":"Land"}});
    accept(
        "Enchantment",
        &[
            asks("BECAME_TARGET", json!({"bySource":land})),
            asks("BECAME_TARGET", json!({"byKeyword":"BACKUP"})),
        ],
        &[
            asks("BECAME_TARGET", json!({"bySource":true})),
            asks("BECAME_TARGET", json!({"byKeyword":true})),
            asks("DIES", json!({"byKeyword":"BACKUP"})),
        ],
    );
}

/// REQ-EVENT-002. CR 120.1. Damage equal to the toughness, by a spell that targets only that.
#[test]
fn req_event_002_damage_compared_with_its_recipient() {
    let asks = |filters: Value| watch(json!({"kind":"DAMAGE_DEALT","filters":filters}));
    accept(
        "Enchantment",
        &[
            asks(json!({"equalsToughness":true})),
            asks(json!({"onlyTargetOfSource":true})),
            asks(json!({"amount":2})),
        ],
        &[asks(json!({"equalsToughness":2}))],
    );
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    set(&mut w, source, asks(json!({"equalsToughness":true})));
    let hit = |w: &mut World, n: i64| {
        run_as(
            w,
            &named(bear)(source),
            json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":it(),
                "amount":{"LITERAL":n}}),
        );
    };
    assert_eq!(hears(&mut w.clone(), |w| hit(w, 1)), 0);
    assert_eq!(hears(&mut w, |w| hit(w, 2)), 1);
}

/// REQ-EVENT-002. CR 305.4, 608.2. A land that wasn't played, and who caused a move.
#[test]
fn req_event_002_who_or_what_moved_a_card() {
    let lands = json!({"zones":["BATTLEFIELD"],"pred":"IS_LAND"});
    let unplayed = watch(json!({"kind":"ENTERS","subject":lands,"filters":{"landPlayed":false}}));
    let caused = |by: &str| {
        watch(
            json!({"kind":"ZONE_CHANGE","filters":{"from":"BATTLEFIELD","to":"GRAVEYARD",
            "causedBy":{"pred":"SAME_AS","ref":by}}}),
        )
    };
    let by_whom = |kind: &str, by: Value| watch(json!({"kind":kind,"filters":{"causedBy":by}}));
    let exiled = |yours: Value| {
        watch(json!({"kind":"EXILED","batch":"ONE_OR_MORE","filters":{"yours":yours}}))
    };
    accept(
        "Enchantment",
        &[
            unplayed.clone(),
            caused("EACH_OPPONENT"),
            by_whom("DIES", json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"})),
            by_whom("DISCARDED", json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"})),
            exiled(json!("HAND_OR_EFFECT")),
            exiled(json!("BATTLEFIELD_OR_GRAVEYARD")),
        ],
        &[
            by_whom("DISCARDED", json!("ATTACKS")),
            by_whom("CAST", json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"})),
            exiled(json!("LIBRARY")),
            exiled(json!(true)),
            watch(json!({"kind":"DIES","filters":{"landPlayed":false}})),
        ],
    );
    let (mut w, source) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Hand, "Land");
    set(&mut w, source, unplayed);
    let mut played = w.clone();
    let heard = hears(&mut played, |w| {
        w.play_land(&mut ChoiceContext::auto_default(), P1, land, 0)
            .unwrap();
    });
    assert_eq!(heard, 0);
    let moved = json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD"});
    let ctx = named(land)(source);
    assert_eq!(hears(&mut w, |w| run_as(w, &ctx, moved)), 1);

    let (mut w, source) = main_phase();
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    set(&mut w, source, caused("CONTROLLER"));
    let ctx = named(bear)(source);
    let destroy = json!({"op":"DESTROY","objects":it()});
    let mut other = w.clone();
    set(&mut other, source, caused("EACH_OPPONENT"));
    assert_eq!(hears(&mut w, |w| run_as(w, &ctx, destroy.clone())), 1);
    assert_eq!(hears(&mut other, |w| run_as(w, &ctx, destroy)), 0);
}

/// REQ-EVENT-002. CR 400.7, 607.2a. The card that is played, as it was in exile.
#[test]
fn req_event_002_the_card_that_is_played() {
    let asks = |filters: Value| watch(json!({"kind":"CARD_PLAYED","filters":filters}));
    let linked = asks(json!({"exiledWith":"kept"}));
    accept(
        "Artifact",
        &[linked, asks(json!({"playedCard":{"pred":"IS_LAND"}}))],
        &[
            asks(json!({"exiledWith":true})),
            asks(json!({"playedCard":"kept"})),
            watch(json!({"kind":"DRAWN","subject":me(),"filters":{"exiledWith":"kept"}})),
        ],
    );
    let (mut w, source) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Hand, "Land");
    set(
        &mut w,
        source,
        asks(json!({"playedCard":{"pred":"IS_LAND"}})),
    );
    let heard = hears(&mut w, |w| {
        w.play_land(&mut ChoiceContext::auto_default(), P1, land, 0)
            .unwrap();
    });
    assert_eq!(heard, 1);
}

/// REQ-DSL-010. CR 603.2d, 702.21a, 309.4c. Rules about ward, rooms and damage to a creature.
#[test]
fn req_dsl_010_rules_about_triggers() {
    let trigger = |action: &str, more: Value| {
        let mut rule = json!({"type":"RULE","kind":"TRIGGER_RULE","action":action,
            "players":me()});
        for (key, value) in more.as_object().unwrap() {
            rule[key] = value.clone();
        }
        law(rule)
    };
    accept(
        "Enchantment",
        &[
            trigger("SUPPRESS", json!({"keyword":"WARD","objects":creatures()})),
            trigger("ADDITIONAL", json!({"rooms":true})),
            trigger(
                "ADDITIONAL",
                json!({"kinds":["DAMAGE_DEALT"],"recipients":creatures()}),
            ),
        ],
        &[
            trigger(
                "ADDITIONAL",
                json!({"keyword":"WARD","objects":creatures()}),
            ),
            trigger(
                "SUPPRESS",
                json!({"keyword":"MENTOR","objects":creatures()}),
            ),
            trigger("SUPPRESS", json!({"rooms":true})),
            trigger(
                "ADDITIONAL",
                json!({"kinds":["DIES"],"recipients":creatures()}),
            ),
        ],
    );
    let (mut w, source) = main_phase();
    assert_eq!(w.extra_rooms(P1), 0);
    set(&mut w, source, trigger("ADDITIONAL", json!({"rooms":true})));
    assert_eq!((w.extra_rooms(P1), w.extra_rooms(P2)), (1, 0));
    let silent = trigger("SUPPRESS", json!({"keyword":"WARD","objects":creatures()}));
    set(&mut w, source, silent);
    let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let land = put(&mut w, P2, ZoneKind::Battlefield, "Land");
    assert!(w.ward_silenced(bear) && !w.ward_silenced(land));
}

/// REQ-DSL-005. CR 608.2i. Numbers about what happened this turn.
#[test]
fn req_dsl_005_what_was_played_countered_or_destroyed() {
    let reads = |key: &str| json!([{"kind":"SPELL","abilityId":"test.spell","effect":[gain(json!({"MEMORY":key}))]}]);
    let mut keys = TURN_DEEDS.to_vec();
    keys.push("opponent.maxNonbasicLands");
    for key in &keys {
        assert!(!refused("Sorcery", reads(key)), "{key}");
    }
    let (mut w, source) = main_phase();
    set(&mut w, source, reads(TURN_DEEDS[4]));
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let _ = put(&mut w, P2, ZoneKind::Battlefield, "Land");
    assert_eq!(w.condition_fact(P1, "opponent.maxNonbasicLands"), Some(1));
    assert_eq!(w.condition_fact(P1, TURN_DEEDS[4]), Some(0));
    let mut foe = super::environment::context(P2, source);
    foe.bindings
        .insert("$it".into(), vec![Referent::Object(relic)]);
    run_as(&mut w, &foe, json!({"op":"DESTROY","objects":it()}));
    assert_eq!(w.condition_fact(P1, TURN_DEEDS[4]), Some(1));
    assert_eq!(w.condition_fact(P2, TURN_DEEDS[4]), Some(0));
}

/// REQ-DSL-010. CR 101.1. Exhaust abilities activated as though they hadn't been.
#[test]
fn req_dsl_010_exhaust_again() {
    let again = json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"EXHAUST_AGAIN",
        "players":me(),"objects":creatures()});
    let mut bare = again.clone();
    bare.as_object_mut().unwrap().remove("objects");
    accept("Enchantment", &[law(again)], &[law(bare)]);
}

/// REQ-EVENT-001. CR 614.1a, 614.1c. Creatures that weren't cast are exiled as they would enter, and
/// only what enters next gets counters.
#[test]
fn req_event_001_rules_about_the_next_entries() {
    let this_turn = |rule: Value| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[rule]})
    };
    let zone = |action: &str, more: Value| {
        let mut rule = json!({"type":"RULE","kind":"ZONE_RULE","action":action});
        for (key, value) in more.as_object().unwrap() {
            rule[key] = value.clone();
        }
        this_turn(rule)
    };
    let spell = |step: &Value| json!([{"kind":"SPELL","abilityId":"test.spell","effect":[step]}]);
    let exile = zone("ENTER_TO_EXILE", json!({"objects":{"pred":"IS_CREATURE"}}));
    let next = zone(
        "ENTER_WITH_COUNTERS",
        json!({"objects":creatures(),"counterKind":"+1/+1","count":2,"once":true}),
    );
    accept(
        "Sorcery",
        &[spell(&exile), spell(&next)],
        &[
            spell(&zone("ENTER_TO_EXILE", json!({}))),
            spell(&zone(
                "ENTER_WITH_COUNTERS",
                json!({"objects":creatures(),"counterKind":"+1/+1","count":2,"once":1}),
            )),
        ],
    );
    let (w, source) = main_phase();
    let enter = |w: &mut World| {
        let id = put(w, P1, ZoneKind::Hand, "Creature");
        let card = w.zones.object(id).unwrap().card;
        let step = json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD"});
        run_as(w, &named(id)(source), step);
        w.zones.object_of_card(card).unwrap()
    };
    let mut a = w.clone();
    run(&mut a, source, exile);
    let id = enter(&mut a);
    assert_eq!(a.zones.object(id).unwrap().zone, ZoneId::Exile);
    let mut b = w;
    run(&mut b, source, next);
    let [first, second] = [enter(&mut b), enter(&mut b)];
    let counters = |id| b.events.markers().counter(id, "+1/+1");
    assert_eq!((counters(first), counters(second)), (2, 0));
}

/// REQ-EVENT-001. CR 614.6, 119.9. Something else happens instead of gaining life.
#[test]
fn req_event_001_life_gain_replaced() {
    let instead = |step: Value| {
        replaces(
            "LIFE_GAINED",
            me(),
            json!({}),
            json!([{"op":"INSTEAD","instructions":[step]}]),
        )
    };
    let cards = instead(draw(json!({"MEMORY":"event.amount"})));
    accept(
        "Enchantment",
        std::slice::from_ref(&cards),
        &[instead(gain(json!({"MEMORY":"event.amount"})))],
    );
    let (mut w, source) = main_phase();
    for _ in 0..3 {
        put(&mut w, P1, ZoneKind::Library, "Land");
    }
    set(&mut w, source, cards);
    let (before, hand) = (life(&w, P1), w.zones.contents(ZoneId::Hand(P1)).len());
    run(&mut w, source, gain(json!({"LITERAL":2})));
    assert_eq!(life(&w, P1), before);
    assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), hand + 2);
}

/// REQ-EVENT-001. CR 614.1a, 107.1a. Damage halved, or raised to the power of the object.
#[test]
fn req_event_001_measured_damage() {
    let to = json!({"players":"ALL_PLAYERS"});
    let changed = |filters: Value, set: Value| {
        replaces(
            "DAMAGE_DEALT",
            to.clone(),
            filters,
            json!([{"op":"MODIFY_EVENT","set":set}]),
        )
    };
    let half = changed(json!({}), json!({"half":"DOWN"}));
    let raised = changed(json!({"combat":false}), json!({"raiseTo":"POWER"}));
    accept(
        "Creature",
        &[half.clone(), raised.clone()],
        &[
            changed(json!({}), json!({"half":"NEAR"})),
            changed(json!({}), json!({"raiseTo":"TOUGHNESS"})),
            changed(json!({"amountBelow":3}), json!({"raiseTo":"POWER"})),
        ],
    );
    let (w, _) = main_phase();
    let dealt = |abilities: &Value, n: i64| {
        let mut w = w.clone();
        let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        set(&mut w, bear, abilities.clone());
        let before = life(&w, P2);
        let step = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
            "recipients":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":n}});
        run(&mut w, bear, step);
        before - life(&w, P2)
    };
    assert_eq!([5, 1].map(|n| dealt(&half, n)), [2, 0]);
    assert_eq!([1, 2, 3].map(|n| dealt(&raised, n)), [2, 2, 3]);
}

/// REQ-EVENT-001. CR 608.2i. Creatures that a source of yours damaged are exiled as they would die.
#[test]
fn req_event_001_damaged_by_your_sources() {
    let dying = |by: Value| {
        replaces(
            "ZONE_CHANGE",
            json!({"pred":"IS_CREATURE"}),
            json!({"from":"BATTLEFIELD","to":"GRAVEYARD","damagedBySourceThisTurn":by}),
            json!([{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]),
        )
    };
    accept(
        "Enchantment",
        &[dying(json!("CONTROLLED"))],
        &[dying(json!("OTHER"))],
    );
}
