// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Movements that name what they moved, replaced explores and draws, rules of resolved effects that
//! replace events, bans on actions of permanents, divided prevention and durations that follow the
//! turn of another player (REQ-DSL-010, REQ-EVENT-001). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceSession, ChoiceTarget, Status};
use crate::interp::{EvalContext, InterpEnv, Referent};
use crate::permanent::{AttackState, AttackTarget};
use fineprint_dsl::ability::RuleKind;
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

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":me()})
}

fn target() -> Value {
    json!({"ref":"TARGET","slot":0})
}

fn counters(w: &World, id: ObjectId, kind: &str) -> i64 {
    w.events.markers().counter(id, kind)
}

fn bound(var: &str) -> Value {
    json!({"ref":"BOUND","var":var})
}

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

fn gain(player: Value, n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":player,"amount":{"LITERAL":n}})
}

fn draw(player: Value) -> Value {
    json!({"op":"DRAW","player":player,"count":{"LITERAL":1}})
}

fn this_turn(rule: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[rule]})
}

fn replacing(event: &str, affected: Value, with: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"test.instead",
        "match":{"event":event,"affected":affected},"replaceWith":with})
}

fn ban(action: &str, more: Value) -> Value {
    let mut ban = json!({"type":"RULE","kind":"PROHIBITION","action":action});
    for (key, value) in more.as_object().unwrap() {
        ban[key] = value.clone();
    }
    ban
}

fn spell(targets: Value, effect: Value) -> Value {
    let mut spell = json!({"kind":"SPELL","abilityId":"test.spell","effect":effect});
    // An ability without targets has no list of them.
    if targets != json!([]) {
        spell["targets"] = targets;
    }
    json!([spell])
}

fn with_target(source: ObjectId, target: Referent) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    ctx.add_target(0, target);
    ctx
}

/// Begins the next turn, which `p` takes.
fn next_turn(w: &mut World, p: PlayerId) {
    let n = w.game.turn().turn_number();
    w.game.set_active_player(Some(p)).unwrap();
    w.game.set_turn_number(n + 1);
    w.begin_turn(p).unwrap();
    live(w);
}

/// REQ-DSL-010. CR 608.2h. The body after a countered spell or a search names the card that it moved.
#[test]
fn req_dsl_010_follow_a_countered_spell_and_a_search() {
    let follow = |first: Value| {
        json!({"op":"FOLLOW_MOVE","bind":"$m","body":[first,
            {"op":"MOVE","objects":bound("$m"),"toZone":"HAND"}]})
    };
    let counter = json!({"op":"COUNTER_SPELL","objects":target(),"destination":"EXILE"});
    let slot = json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]}}]);
    let step = follow(counter.clone());
    round_trip(&step);
    assert!(!refused("Instant", spell(slot, json!([step]))));
    let mut abilities = counter;
    abilities["abilities"] = json!(true);
    unreadable(follow(abilities));

    let (mut w, source) = main_phase();
    let relic = put(&mut w, P1, ZoneKind::Library, "Artifact");
    let search = |more: &str| {
        let mut step = json!({"op":"SEARCH_LIBRARY","player":me(),"count":{"LITERAL":1},
            "toZone":"LIBRARY","position":"TOP","selector":{"zones":["LIBRARY"],
                "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}});
        if !more.is_empty() {
            step[more] = json!(true);
        }
        json!({"op":"FOLLOW_MOVE","bind":"$found","body":[step,
            {"op":"MOVE","objects":bound("$found"),"toZone":"BATTLEFIELD"}]})
    };
    let step = search("");
    round_trip(&step);
    let card = w.zones.object(relic).unwrap().card;
    let ctx = super::environment::context(P1, source);
    let step = op(step);
    // CR 701.23b. A search for some quality finds nothing by default.
    let w = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &step),
        |_| {
            Some(ChoiceResponse::SubmitObjectSelection {
                objects: vec![relic],
            })
        },
    );
    let found = w.zones.object_of_card(card).unwrap();
    assert!(w.permanents.get(found).is_some(), "the card it found");
}

/// REQ-EVENT-001. CR 614.6, 614.11. The instructions of a replaced draw name who would have drawn.
#[test]
fn req_event_001_replaced_draw_knows_the_player() {
    let (mut w, source) = main_phase();
    let instead = json!([{"op":"INSTEAD","instructions":[gain(json!({"ref":"THAT_PLAYER"}), 3)]}]);
    let ability = json!([replacing("DRAWN", everyone(), instead)]);
    assert!(!refused("Enchantment", ability.clone()));
    set(&mut w, source, ability);
    let before = [P1, P2].map(|p| (life(&w, p), hand(&w, p)));
    run(&mut w, source, draw(json!({"ref":"EACH_OPPONENT"})));
    assert_eq!((life(&w, P1), hand(&w, P1)), before[0]);
    assert_eq!((life(&w, P2), hand(&w, P2)), (before[1].0 + 3, before[1].1));
}

/// REQ-EVENT-001. CR 614.5, 614.6. An explore is replaced once, also by something with an explore.
#[test]
fn req_event_001_replaced_explore() {
    let (mut w, source) = main_phase();
    let explore = |o: Value| json!({"op":"EXPLORE","objects":o});
    let ability = json!([replacing(
        "EXPLORE",
        json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"CONTROLLED_BY","player":me()}]}),
        json!([{"op":"INSTEAD","instructions":[gain(me(), 1),
            explore(bound("$replacedObject"))]}]),
    )]);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    let foe = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let before = life(&w, P1);
    run(&mut w, source, explore(json!({"ref":"SELF"})));
    assert_eq!(life(&w, P1), before + 1);
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$foe".into(), vec![Referent::Object(foe)]);
    run_as(&mut w, &ctx, explore(bound("$foe")));
    assert_eq!(life(&w, P1), before + 1, "another player's creature");
    assert!(refused(
        "Creature",
        json!([replacing(
            "EXPLORE",
            json!({"ref":"SELF"}),
            json!([{"op":"SKIP"}])
        )])
    ));
}

/// REQ-EVENT-001. CR 614.11. A resolved effect replaces the draws of its target.
#[test]
fn req_event_001_draws_of_a_target_are_replaced() {
    let step = this_turn(json!({"type":"RULE","kind":"DRAW_RULE","uses":1,
        "ability":replacing("DRAWN", target(),
            json!([{"op":"INSTEAD","instructions":[gain(me(), 2)]}]))}));
    let slot = json!([{"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}]);
    assert!(!refused("Sorcery", spell(slot, json!([step]))));
    let (mut w, source) = main_phase();
    run_as(&mut w, &with_target(source, Referent::Player(P2)), step);
    let (gained, held) = (life(&w, P1), hand(&w, P2));
    run(&mut w, source, draw(me()));
    assert_eq!(life(&w, P1), gained);
    for _ in 0..2 {
        run(&mut w, source, draw(json!({"ref":"EACH_OPPONENT"})));
    }
    assert_eq!((life(&w, P1), hand(&w, P2)), (gained + 2, held + 1));
}

/// REQ-EVENT-001. CR 614.1a. Damage of some amount or more becomes a smaller amount.
#[test]
fn req_event_001_large_damage_is_cut() {
    let cut = |n: i64| {
        let mut a = replacing(
            "DAMAGE_DEALT",
            everyone(),
            json!([{"op":"MODIFY_EVENT","set":{"amount":1}}]),
        );
        a["match"]["filters"] = json!({"amountAtLeast":n});
        json!([a])
    };
    assert!(!refused("Enchantment", cut(4)));
    assert!(refused("Enchantment", cut(0)));
    let (mut w, source) = main_phase();
    set(&mut w, source, cut(4));
    for (dealt, lost) in [(3, 3), (4, 1), (6, 1)] {
        let mut w = w.clone();
        let before = life(&w, P2);
        run(
            &mut w,
            source,
            json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"amount":{"LITERAL":dealt},
                "recipients":{"ref":"EACH_OPPONENT"}}),
        );
        assert_eq!(life(&w, P2), before - lost, "{dealt}");
    }
}

/// REQ-EVENT-001. CR 614.1a, 701.9a. A card discarded because of an effect goes elsewhere.
#[test]
fn req_event_001_discard_by_an_effect_is_replaced() {
    let ability = |cause: &str| {
        let mut a = replacing(
            "ZONE_CHANGE",
            json!({"pred":"OWNED_BY","player":me()}),
            json!([{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]),
        );
        a["match"]["filters"] = json!({"from":"HAND","discardCause":cause});
        json!([a])
    };
    let discard = json!({"op":"DISCARD","player":everyone(),"count":{"LITERAL":1}});
    let (mut w, source) = main_phase();
    for (cause, exiled) in [("EFFECT", 1), ("OPPONENT", 0)] {
        assert!(!refused("Enchantment", ability(cause)));
        set(&mut w, source, ability(cause));
        let mut w = w.clone();
        run(&mut w, source, discard.clone());
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), exiled, "{cause}");
    }
    assert!(refused("Enchantment", ability("COST")));
}

/// REQ-EVENT-001. CR 611.2c, 614.1c. Rules that last a turn put counters on entrants, exile what
/// would go to a graveyard, and change how many counters are put.
#[test]
fn req_event_001_resolved_rules_that_replace() {
    let zone = |action: &str, more: Value| {
        let mut rule = json!({"type":"RULE","kind":"ZONE_RULE","action":action});
        for (key, value) in more.as_object().unwrap() {
            rule[key] = value.clone();
        }
        this_turn(rule)
    };
    let enter = zone(
        "ENTER_WITH_COUNTERS",
        json!({"objects":mine(),"counterKind":"+1/+1","count":2}),
    );
    let exile = zone("GRAVEYARD_TO_EXILE", json!({"players":me()}));
    let more = zone(
        "COUNTERS_PUT",
        json!({"ability":replacing("COUNTERS_PUT",
            json!({"pred":"CONTROLLED_BY","player":me()}),
            json!([{"op":"MODIFY_EVENT","set":{"add":1}}]))}),
    );
    for step in [&enter, &exile, &more] {
        assert!(
            !refused("Sorcery", spell(json!([]), json!([step]))),
            "{step}"
        );
    }
    for bad in [
        zone("ENTER_WITH_COUNTERS", json!({"objects":mine(),"count":2})),
        zone("GRAVEYARD_TO_EXILE", json!({"players":target()})),
        zone("COUNTERS_PUT", json!({})),
    ] {
        assert!(refused("Sorcery", spell(json!([]), json!([bad]))), "{bad}");
    }

    let (w, source) = main_phase();
    let bind = |id: ObjectId| {
        let mut ctx = super::environment::context(P1, source);
        ctx.bindings.insert("$x".into(), vec![Referent::Object(id)]);
        ctx
    };
    let mut a = w.clone();
    run(&mut a, source, enter);
    let bear = put(&mut a, P1, ZoneKind::Hand, "Creature");
    let card = a.zones.object(bear).unwrap().card;
    run_as(
        &mut a,
        &bind(bear),
        json!({"op":"MOVE","objects":bound("$x"),"toZone":"BATTLEFIELD"}),
    );
    let bear = a.zones.object_of_card(card).unwrap();
    assert_eq!(counters(&a, bear, "+1/+1"), 2);
    assert_eq!(counters(&a, source, "+1/+1"), 0, "it was there before");

    let mut b = w.clone();
    let [own, foe] = [P1, P2].map(|p| put(&mut b, p, ZoneKind::Battlefield, "Creature"));
    run(&mut b, source, exile);
    for id in [own, foe] {
        run_as(
            &mut b,
            &bind(id),
            json!({"op":"DESTROY","objects":bound("$x")}),
        );
    }
    assert_eq!(b.zones.contents(ZoneId::Exile).len(), 1);
    assert_eq!(b.zones.contents(ZoneId::Graveyard(P2)).len(), 1);

    let mut c = w;
    run(&mut c, source, more);
    run(
        &mut c,
        source,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge","count":{"LITERAL":2}}),
    );
    assert_eq!(counters(&c, source, "charge"), 3);
}

/// REQ-DSL-010. CR 608.2d. Counters of a chosen kind are removed, and none without a choice.
#[test]
fn req_dsl_010_counters_of_a_chosen_kind() {
    let step = json!({"op":"REMOVE_COUNTERS","objects":{"ref":"SELF"},"kind":{"chosen":"$k"},
        "count":{"LITERAL":1}});
    round_trip(&step);
    let mut bad = step.clone();
    bad["kind"] = json!({"chosen":1});
    unreadable(bad);
    let (mut w, source) = main_phase();
    for kind in ["charge", "time"] {
        run(
            &mut w,
            source,
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,
                "count":{"LITERAL":2}}),
        );
    }
    run(&mut w, source, step.clone());
    assert_eq!(counters(&w, source, "charge"), 2);
    let mut ctx = super::environment::context(P1, source);
    ctx.chosen
        .insert("$k".into(), crate::interp::ChosenValue::Word("time".into()));
    run_as(&mut w, &ctx, step);
    assert_eq!(counters(&w, source, "charge"), 2);
    assert_eq!(counters(&w, source, "time"), 1);
}

/// REQ-LAYER-003. CR 402.2. The maximum hand size is a value that is read again each time.
#[test]
fn req_layer_003_maximum_hand_size_from_a_value() {
    let size =
        |set: Value| rule(json!({"type":"RULE","kind":"MAX_HAND_SIZE","players":me(),"set":set}));
    let of_counters = size(json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}}));
    assert!(!refused("Artifact", of_counters.clone()));
    assert!(refused("Artifact", size(json!("many"))));
    let (mut w, source) = main_phase();
    set(&mut w, source, of_counters);
    for n in [0, 1] {
        let rules = w.live_rules().unwrap();
        let [entry] = rules.entries(RuleKind::MaxHandSize) else {
            panic!("one rule");
        };
        assert_eq!(entry.modification.params["set"], json!(n));
        run(
            &mut w,
            source,
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge",
                "count":{"LITERAL":1}}),
        );
    }
}

/// REQ-LAYER-003. CR 101.2. Permanents that can't be sacrificed or untapped, or phase out.
#[test]
fn req_layer_003_bans_on_actions_of_permanents() {
    let (w, source) = main_phase();
    let own = json!({"objects":{"ref":"SELF"}});
    for action in ["SACRIFICE", "UNTAP", "PHASE_IN", "PHASE_OUT"] {
        assert!(
            !refused("Creature", rule(ban(action, own.clone()))),
            "{action}"
        );
        assert!(
            refused("Creature", rule(ban(action, json!({})))),
            "{action}"
        );
    }
    let mut a = w.clone();
    run(
        &mut a,
        source,
        json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"SELF"}}),
    );
    set(&mut a, source, rule(ban("UNTAP", own.clone())));
    run(
        &mut a,
        source,
        json!({"op":"TAP_OR_UNTAP","action":"UNTAP","objects":{"ref":"SELF"}}),
    );
    assert!(a.permanents.get(source).unwrap().status().tapped);
    assert!(!a.can_untap_in_step(&a.play.rules, source));

    let mut b = w.clone();
    set(&mut b, source, rule(ban("SACRIFICE", own.clone())));
    let other = put(&mut b, P1, ZoneKind::Battlefield, "Creature");
    run(
        &mut b,
        source,
        json!({"op":"SACRIFICE","player":me(),"selector":mine(),"count":{"LITERAL":2}}),
    );
    assert!(b.zones.object(source).is_some());
    assert!(b.zones.object(other).is_none());

    let mut c = w;
    set(&mut c, source, rule(ban("PHASE_OUT", own)));
    run(
        &mut c,
        source,
        json!({"op":"PHASE_OUT","objects":{"ref":"SELF"}}),
    );
    assert!(!c.permanents.get(source).unwrap().status().phased_out);
}

/// REQ-LAYER-003. CR 101.2. A limit counts only the spells of its kind, and a ban on loyalty
/// abilities names them.
#[test]
fn req_layer_003_bans_for_a_kind_of_spell_or_ability() {
    let limit = |objects: Value| {
        rule(ban(
            "CAST",
            json!({"maxSpellsPerTurn":1,"players":everyone(),"objects":objects}),
        ))
    };
    let noncreature = json!({"zones":["STACK"],"op":"NOT","condition":{"pred":"IS_CREATURE"}});
    assert!(!refused("Enchantment", limit(noncreature.clone())));
    assert!(refused("Enchantment", limit(json!({"ref":"SELF"}))));
    let loyalty = |action: &str, word: Value| {
        rule(ban(
            action,
            json!({"activationKeyword":word,"players":everyone(),"objects":{"zones":["BATTLEFIELD"],
                "pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}}}),
        ))
    };
    assert!(!refused(
        "Enchantment",
        loyalty("ACTIVATE", json!("LOYALTY"))
    ));
    assert!(refused("Enchantment", loyalty("ACTIVATE", json!(1))));
    assert!(refused("Enchantment", loyalty("CAST", json!("LOYALTY"))));

    let (mut w, source) = main_phase();
    set(&mut w, source, limit(noncreature));
    let banned = |w: &World| {
        // The rule is live all the time. It names the players who have reached the limit.
        let rules = w.live_rules().unwrap();
        rules.applying(RuleKind::Prohibition, P1).next().is_some()
    };
    for (kind, stopped) in [("Creature", false), ("Artifact", true)] {
        let mut w = w.clone();
        let id = put(&mut w, P1, ZoneKind::Hand, kind);
        let view = InterpEnv::object(&w, id).unwrap();
        w.play.cast.push((P1, view));
        assert_eq!(banned(&w), stopped, "{kind}");
    }
}

/// REQ-DSL-015. CR 508.7a. What an attacking creature attacks is chosen again.
#[test]
fn req_dsl_015_reselect_what_a_creature_attacks() {
    let step = json!({"op":"NATIVE_EFFECT","id":"native.combat.reselect_attack","version":1,
        "params":{"objects":{"ref":"SELF"}}});
    let (mut w, source) = main_phase();
    let planar = put(&mut w, P2, ZoneKind::Battlefield, "Luminary");
    let ctx = super::environment::context(P1, source);
    let choose = |w: &World| {
        let (ctx, step) = (ctx.clone(), op(step.clone()));
        answered(
            w,
            move |w, c| w.instruction(c, &ctx, &step),
            |_| {
                Some(ChoiceResponse::SelectTargets {
                    targets: vec![vec![ChoiceTarget::Object(planar)]],
                })
            },
        )
    };
    let idle = choose(&w);
    assert_eq!(idle.permanents.attack_target(source), None);
    w.begin_phase(Phase::Combat).unwrap();
    w.permanents
        .set_attack(
            source,
            AttackState::Attacking(Some(AttackTarget::Player(P2))),
        )
        .unwrap();
    let w = choose(&w);
    assert_eq!(
        w.permanents.attack_target(source),
        Some(AttackTarget::Permanent(planar))
    );
}

/// REQ-DSL-010. CR 514.2, 603.7b. An effect lasts through the next turn of another player, and a
/// prohibition can wait for that turn to begin.
#[test]
fn req_dsl_010_until_the_end_of_another_players_next_turn() {
    let lasting = |from_start: bool, effect: Value| {
        let mut duration =
            json!({"kind":"UNTIL_END_OF_NEXT_TURN_OF","player":{"ref":"EACH_OPPONENT"}});
        if from_start {
            duration["fromTurnStart"] = json!(true);
        }
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[effect]})
    };
    let quiet = ban("CAST", json!({"players":{"ref":"EACH_OPPONENT"}}));
    let hand_size = json!({"type":"RULE","kind":"MAX_HAND_SIZE","players":me(),"set":2});
    round_trip(&lasting(true, quiet.clone()));
    unreadable(lasting(true, hand_size));
    let (w, source) = main_phase();
    let bans = |w: &World| w.live_rules().unwrap().entries(RuleKind::Prohibition).len();
    for (from_start, now) in [(false, 1), (true, 0)] {
        let mut w = w.clone();
        run(&mut w, source, lasting(from_start, quiet.clone()));
        assert_eq!(bans(&w), now);
        next_turn(&mut w, P2);
        assert_eq!(bans(&w), 1);
    }
    let trigger = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":false,
        "duration":{"kind":"UNTIL_END_OF_NEXT_TURN_OF","player":{"ref":"EACH_OPPONENT"}},
        "trigger":{"mode":"EVENT","event":{"kind":"DRAWN","subject":everyone()}},
        "effect":[gain(me(), 1)]});
    round_trip(&trigger);
    let mut w = w;
    run(&mut w, source, trigger);
    let waits = |w: &World| {
        let mut w = w.clone();
        let before = w.play.waiting.len();
        run(&mut w, source, draw(me()));
        w.play.waiting.len() - before
    };
    assert_eq!(waits(&w), 1);
    let delayed = &mut w.play.hooks.flow.delayed;
    delayed.expire_at(&crate::effects::TurnEvent::CleanupStep);
    assert_eq!(waits(&w), 1, "the turn of its controller");
    next_turn(&mut w, P2);
    assert_eq!(waits(&w), 1);
    let delayed = &mut w.play.hooks.flow.delayed;
    delayed.expire_at(&crate::effects::TurnEvent::CleanupStep);
    assert_eq!(waits(&w), 0);
}

/// REQ-DSL-010. CR 601.2d, 615.7. A prevention is divided among its targets as it is announced.
#[test]
fn req_dsl_010_divided_prevention() {
    let step = |more: Value| {
        let mut step = json!({"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "recipients":target(),"amount":{"LITERAL":5},"divided":true});
        for (key, value) in more.as_object().unwrap() {
            step[key] = value.clone();
        }
        step
    };
    round_trip(&step(json!({})));
    unreadable(step(json!({"nextTime":true})));
    unreadable(step(json!({"recipients":{"ref":"SELF"}})));
    unreadable(step(json!({"divided":false})));
    let slot = json!([{"slot":0,"min":1,"max":5,
        "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}]);
    assert!(!refused("Instant", spell(slot, json!([step(json!({}))]))));
}

/// REQ-EVENT-001. CR 614.1e. Counters are put on a permanent as it is turned face up.
#[test]
fn req_event_001_counters_as_it_is_turned_face_up() {
    let ability = |set: Value| {
        json!([replacing(
            "TURNED_FACE_UP",
            json!({"ref":"SELF"}),
            json!([{"op":"MODIFY_EVENT","set":set}])
        )])
    };
    let counted = ability(json!({"counterKind":"+1/+1","counterCount":2,
        "counterMultiplier":"VALUE","counterValue":{"COUNT":mine()}}));
    assert!(!refused("Creature", counted.clone()));
    assert!(refused("Creature", ability(json!({"counterKind":"+1/+1"}))));
    let (mut w, source) = main_phase();
    put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let own = w.permanents.ids().into_iter();
    let own = own.filter(|id| w.live_controller(*id) == Some(P1)).count() as i64;
    set(&mut w, source, counted);
    for (op, expected) in [("TURN_FACE_DOWN", 0), ("TURN_FACE_UP", 2 * own)] {
        run(&mut w, source, json!({"op":op,"objects":{"ref":"SELF"}}));
        live(&mut w);
        assert_eq!(counters(&w, source, "+1/+1"), expected);
    }
}

/// REQ-EVENT-001. CR 614.12a. What is done as a permanent enters happens first, and its counters
/// can follow from it.
#[test]
fn req_event_001_instructions_as_it_enters() {
    let act = json!({"op":"INSTEAD","instructions":[{"op":"DESTROY","objects":mine()}]});
    let grow = json!({"op":"MODIFY_EVENT","set":{"counterKind":"+1/+1","counterCount":2,
        "counterMultiplier":"entry.moved"}});
    let ability = |ops: Value| json!([replacing("ENTERS", json!({"ref":"SELF"}), ops)]);
    assert!(!refused("Creature", ability(json!([act, grow]))));
    assert!(refused("Creature", ability(json!([grow, act]))));
    assert!(refused(
        "Creature",
        json!([replacing("ENTERS", mine(), json!([act]))])
    ));
    let (mut w, source) = main_phase();
    let giant = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, giant, ability(json!([act, grow])));
    let card = w.zones.object(giant).unwrap().card;
    let held = w.permanents.ids().into_iter();
    let held = held.filter(|id| w.live_controller(*id) == Some(P1)).count() as i64;
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$x".into(), vec![Referent::Object(giant)]);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"MOVE","objects":bound("$x"),"toZone":"BATTLEFIELD"}),
    );
    let giant = w.zones.object_of_card(card).unwrap();
    assert!(w.permanents.get(giant).is_some());
    assert!(w.permanents.get(source).is_none());
    assert_eq!(counters(&w, giant, "+1/+1"), 2 * held);
}
