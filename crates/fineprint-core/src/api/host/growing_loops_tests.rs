// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Chains of state-based actions that never end (docs/DECISIONS.md "#422 — Endless chains of
//! state-based actions"). Synthetic definitions only.
use super::host_tests::world;
use super::*;
use crate::api::test_support::P1;
use crate::choice::ChoiceSession;
use crate::effects::StateHost;
use crate::layers::{
    Affected, ContinuousEffect, EffectOrigin, LayerModification, PlayerAffected, PlayerPassEffect,
    PostLayerEffects, RuleEffect,
};
use crate::loops::{LoopConfig, LoopDetector, LoopVerdict};
use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect, Shield};
use crate::turn::settle_before_priority;
use fineprint_base::ids::{EffectId, Timestamp};
use fineprint_dsl::ability::{AbilityAST, Layer};
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

fn lit(n: i64) -> Value {
    json!({"LITERAL":n})
}

fn gain(n: i64) -> Value {
    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(n)})
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).expect("player").life()
}

/// A world in which the 2/2 of player 1 has `abilities` and 2 damage marked on it.
fn hurt(abilities: Value) -> (World, ObjectId) {
    let (mut w, id) = world(3, 0);
    let card = w.zones.object(id).expect("object").card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&card);
    def.expect("definition").faces[0].abilities =
        serde_json::from_value(abilities).expect("abilities");
    w.game.set_active_player(Some(P1)).expect("active");
    w.execute_one(crate::events::GameEvent::Damage {
        source: None,
        source_controller: None,
        target: crate::events::DamageTarget::Object(id),
        amount: 2,
        combat: false,
    })
    .expect("damage");
    (w, id)
}

/// Settles with a budget of `budget` checks. A question is answered by its default.
fn settled(mut w: World, budget: u64) -> World {
    let mut c = ChoiceContext::auto_default();
    c.loops = Some(LoopDetector::new(LoopConfig::new(budget).expect("budget")));
    settle_before_priority(&mut w, &mut c).expect("settles");
    w
}

/// "If this would be put into a graveyard, `instead`", with the members of `extra`.
fn stay(instead: Value, extra: Value) -> Value {
    let mut a = json!({"kind":"REPLACEMENT","abilityId":"stay",
        "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
        "replaceWith":[{"op":"INSTEAD","instructions":[instead]}]});
    for (key, value) in extra.as_object().into_iter().flatten() {
        a[key] = value.clone();
    }
    a
}

fn put(kind: &str, objects: Value) -> Value {
    json!({"op":"PUT_COUNTERS","objects":objects,"kind":kind,"count":lit(1)})
}

fn me() -> Value {
    json!({"ref":"SELF"})
}

fn my_life() -> Value {
    json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}})
}

fn compare(lhs: Value, cmp: &str, n: i64) -> Value {
    json!({"pred":"COMPARE","cmp":cmp,"lhs":lhs,"rhs":lit(n)})
}

fn rule(kind: &str, extra: Value) -> Value {
    let mut a = json!({"kind":"STATIC","abilityId":"rule",
        "effects":[{"type":"RULE","kind":kind}]});
    for (key, value) in extra.as_object().into_iter().flatten() {
        a[key] = value.clone();
    }
    a
}

/// Another permanent of player 1 with `abilities`.
fn permanent(w: &mut World, abilities: Value) -> ObjectId {
    let mut def = w.defs.values().next().expect("definition").clone();
    def.faces[0].abilities = serde_json::from_value(abilities).expect("abilities");
    let card = w.game.issue_card_id().expect("card");
    Arc::make_mut(&mut w.defs).insert(card, def);
    let to = MoveRequest::new(ZoneKind::Battlefield);
    let id = w.zones.create_object(&mut w.ids, card, P1, to).expect("id");
    w.permanents.enter(id, P1, 0).expect("enters");
    id
}

/// How a chain ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// CR 104.4b.
    Draw,
    /// The budget is spent (SRS 12.1 item 5).
    Pause,
    /// By itself.
    Itself,
}

/// Settles `w` with a budget of 60 checks.
fn end(w: World) -> (End, World) {
    let w = settled(w, 60);
    let end = match &w.game_over {
        Some(over) if over.reason == GameOverReason::Draw => End::Draw,
        _ if w.play.loop_paused => End::Pause,
        _ => End::Itself,
    };
    (end, w)
}

/// How the chain of a creature with `abilities` ends.
fn chain(abilities: Value) -> End {
    end(hurt(abilities).0).0
}

/// REQ-LOOP-001; CR 104.4b, 704.3, 704.5a: decision 1's draws. A number that grows without
/// anything reading it doesn't hide the loop, and triggers only wait meanwhile.
#[test]
fn req_loop_001_growing_numbers_nothing_reads_are_a_draw() {
    let whenever = json!({"kind":"TRIGGERED","abilityId":"when","trigger":{"mode":"EVENT",
        "event":{"kind":"LIFE_GAINED","subject":{"players":"ALL_PLAYERS"}}},"effect":[gain(1)]});
    let (over, w) = end(hurt(json!([stay(gain(1), json!({}))])).0);
    assert_eq!(over, End::Draw);
    assert!(w.events.log().len() < 5, "after a few checks");
    assert!(life(&w, P1) < 25, "{}", life(&w, P1));
    let over = w.game_over.expect("over");
    assert!(over.winners.is_empty() && over.losers.is_empty());
    for abilities in [
        json!([stay(put("charge", me()), json!({}))]),
        json!([stay(put("test", me()), json!({}))]),
        json!([stay(gain(1), json!({})), whenever]),
        // The life total may be large, or the chain may have both numbers grow.
        json!([stay(
            json!({"op":"REPEAT","times":lit(2),"body":[gain(7)]}),
            json!({})
        )]),
        json!([stay(
            json!({"op":"IF","cond":compare(lit(1), "EQ", 1),
            "then":[gain(1), put("charge", me())]}),
            json!({})
        )]),
        // Keywords, rules and abilities that read something else.
        json!([stay(gain(1), json!({})),
            {"kind":"KEYWORD","abilityId":"f","keyword":"FLYING"},
            {"kind":"KEYWORD","abilityId":"p","keyword":"PROTECTION","params":{"from":"EVERYTHING"}},
            rule("DRAW_RULE", json!({"condition":{"pred":"CONTROLS","selector":
                {"zones":["BATTLEFIELD"],"pred":"IS_LAND"}}}))]),
        // The gain itself is modified, by the same amount each time.
        json!([stay(
            put("charge", me()),
            json!({"condition":{"op":"NOT","condition":
            {"pred":"HAS_COUNTER","kind":"test"}}})
        )]),
    ] {
        assert_eq!(chain(abilities.clone()), End::Draw, "{abilities}");
    }
}

/// REQ-LOOP-001, REQ-SBA-001; CR 104.4b, 704.5a: a chain that ends by itself is played to its end.
#[test]
fn req_loop_001_chains_that_end_are_played_to_their_end() {
    let lose = json!({"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)});
    let (over, w) = end(hurt(json!([stay(lose, json!({}))])).0);
    assert_eq!((over, life(&w, P1)), (End::Itself, 0));
    assert_eq!(w.game_over.expect("over").losers, [P1]);
    // It applies only below 50 life, or until 50 life was gained this turn.
    let gained = json!({"HISTORY":{"LIFE_GAINED_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}});
    for condition in [compare(my_life(), "LT", 50), compare(gained, "LT", 30)] {
        let (over, w) = end(hurt(json!([stay(gain(1), json!({"condition":condition}))])).0);
        assert_eq!((over, life(&w, P1)), (End::Itself, 50));
        assert_eq!(w.zones.len(ZoneId::Graveyard(P1)), 1);
    }
    // It applies only while it has fewer than 30 counters.
    let few = json!({"pred":"COMPARE","cmp":"LT","rhs":lit(30),
        "lhs":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}}});
    let (over, w) = end(hurt(json!([stay(put("charge", me()), json!({"condition":few}))])).0);
    assert_eq!(over, End::Itself);
    assert_eq!(w.zones.len(ZoneId::Graveyard(P1)), 1);
}

/// REQ-LOOP-001; CR 104.4b, 122.1a-j, 702.184a, 711.2a, 704.5s: a counter with a meaning in the
/// rules never makes a draw, whatever its spelling; nor does a player's counter.
#[test]
fn req_loop_001_counters_with_a_meaning_are_no_draw() {
    let other = |w: &mut World| permanent(w, json!([]));
    for kind in [
        "level",
        "Level",
        "lore",
        "time",
        "age",
        "fade",
        "stun",
        "hone",
        "loyalty",
        "defense",
        "+1/+0",
        "+0/+0",
        "flying",
        "hexproof from red",
        "energy",
        "experience",
        "ticket",
        "rad",
        "poison",
    ] {
        let (mut w, _) = hurt(json!([stay(
            put(kind, json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})),
            json!({})
        )]));
        other(&mut w);
        let (over, _) = end(w);
        assert_ne!(over, End::Draw, "{kind}");
    }
    // A charge counter on a station card, by the layout or by the keyword.
    let station = json!({"kind":"KEYWORD","abilityId":"s","keyword":"STATION"});
    assert_eq!(
        chain(json!([stay(put("charge", me()), json!({})), station])),
        End::Pause
    );
    let (mut w, id) = hurt(json!([stay(put("charge", me()), json!({}))]));
    let card = w.zones.object(id).expect("object").card;
    let def = Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("definition");
    def.layout = fineprint_dsl::card::LayoutBehavior::Station;
    assert_eq!(end(w).0, End::Pause);
    assert_eq!(
        chain(json!([stay(
            put("charge", json!({"ref":"CONTROLLER"})),
            json!({})
        )])),
        End::Pause
    );
}

/// REQ-LOOP-001; CR 104.4b: whatever reads the number, or may read it, prevents the draw, on
/// whatever object and wherever it functions.
#[test]
fn req_loop_001_a_reader_prevents_the_draw() {
    let reads = compare(my_life(), "GE", 1000);
    let history = compare(
        json!({"HISTORY":{"LIFE_GAINED_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}),
        "GE",
        1000,
    );
    let memory = compare(json!({"MEMORY":"n"}), "GE", 1000);
    let elsewhere = |to: &str, replace: Value| {
        json!([{"kind":"REPLACEMENT","abilityId":"other",
        "match":{"event":"DRAWN","affected":{"players":"ALL_PLAYERS"}},"replaceWith":replace,
        "functionsIn":[to]}])
    };
    let native = json!([{"op":"INSTEAD","instructions":[
        {"op":"NATIVE_EFFECT","id":"native.turn.end_turn","version":1,"params":{}}]}]);
    let amount = json!([{"op":"INSTEAD","instructions":[
        {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":my_life()}]}]);
    let quiet = json!([{"op":"INSTEAD","instructions":[gain(1)]}]);
    let given = json!({"kind":"STATIC","abilityId":"gives","effects":[{"type":"CHAR","layer":"6",
        "affected":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},
        "modification":{"op":"ADD_ABILITY",
            "ability":rule("MAX_HAND_SIZE", json!({"condition":reads}))}}]});
    let cases = [
        (
            json!([rule("MAX_HAND_SIZE", json!({"condition":reads}))]),
            End::Pause,
        ),
        (
            json!([rule("MAX_HAND_SIZE", json!({"condition":history}))]),
            End::Pause,
        ),
        (
            json!([rule("MAX_HAND_SIZE", json!({"condition":memory}))]),
            End::Pause,
        ),
        (json!([rule("MAX_HAND_SIZE", json!({}))]), End::Draw),
        (json!([given]), End::Pause),
        (elsewhere("BATTLEFIELD", native), End::Pause),
        (elsewhere("BATTLEFIELD", amount.clone()), End::Pause),
        (elsewhere("BATTLEFIELD", quiet), End::Draw),
        // It doesn't function there.
        (elsewhere("GRAVEYARD", amount.clone()), End::Draw),
    ];
    for (abilities, expected) in cases {
        let (mut w, _) = hurt(json!([stay(gain(1), json!({}))]));
        permanent(&mut w, abilities.clone());
        assert_eq!(end(w).0, expected, "{abilities}");
    }
    // The same in a graveyard and in exile, face up; a hidden card says nothing.
    for (zone, expected) in [
        (ZoneKind::Graveyard, End::Pause),
        (ZoneKind::Hand, End::Draw),
        (ZoneKind::Library, End::Draw),
    ] {
        let (mut w, _) = hurt(json!([stay(gain(1), json!({}))]));
        let mut def = w.defs.values().next().expect("definition").clone();
        def.faces[0].abilities =
            serde_json::from_value(elsewhere("GRAVEYARD", amount.clone())).expect("abilities");
        let card = w.game.issue_card_id().expect("card");
        Arc::make_mut(&mut w.defs).insert(card, def);
        let to = MoveRequest::new(zone);
        w.zones.create_object(&mut w.ids, card, P1, to).expect("id");
        assert_eq!(end(w).0, expected, "{zone:?}");
    }
    // Native code in the chain, and an amount that is read.
    for instead in [
        json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MATH":{"op":"MIN",
            "lhs":my_life(),"rhs":lit(1)}}}),
        json!({"op":"IF","cond":reads,"then":[gain(2)],"else":[gain(1)]}),
    ] {
        assert_eq!(
            chain(json!([stay(instead.clone(), json!({}))])),
            End::Pause,
            "{instead}"
        );
    }
}

/// REQ-LOOP-001; CR 104.4b, 611.2b, 704.5g: a creature whose toughness an effect raises for as long
/// as a life total is low, and one that a life total saves.
#[test]
fn req_loop_001_toughness_that_depends_on_life_ends_the_chain() {
    // -1/-1 for as long as its controller has less than 40 life.
    let (mut w, id) = hurt(json!([stay(gain(1), json!({}))]));
    w.events.markers_mut().clear_all_damage();
    let weaker: Instruction = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
        "effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
            "modification":{"op":"MODIFY_PT","power":-2,"toughness":-2}}],
        "duration":{"kind":"FOR_AS_LONG_AS","predicate":compare(my_life(), "LT", 40)}}))
    .expect("instruction");
    let mut c = ChoiceContext::auto_default();
    w.instruction(&mut c, &environment::context(P1, id), &weaker)
        .expect("weaker");
    let (over, w) = end(w);
    assert_eq!((over, life(&w, P1)), (End::Itself, 40));
    assert_eq!(w.zones.len(ZoneId::Graveyard(P1)), 0);
}

/// REQ-LOOP-001; CR 104.4b: a printed replacement ability with a number of uses does nothing in
/// play (docs/DECISIONS.md "#451"). So it makes no chain, and an unrelated one stops no draw.
#[test]
fn req_loop_001_a_printed_shield_makes_no_chain_and_stops_no_draw() {
    for instead in [gain(1), put("charge", me())] {
        for shield in [json!({"uses":1}), json!({"uses":40})] {
            let abilities = json!([stay(instead.clone(), json!({"shield":shield}))]);
            assert_ne!(chain(abilities), End::Draw, "{instead} {shield}");
        }
        assert_eq!(chain(json!([stay(instead.clone(), json!({}))])), End::Draw);
    }
    // The other permanent's ability doesn't function, so nothing can use it up: the position really
    // repeats, apart from the number that grows.
    for (instead, expected) in [(gain(0), End::Draw), (gain(1), End::Draw)] {
        let (mut w, _) = hurt(json!([stay(instead.clone(), json!({}))]));
        permanent(&mut w, json!([stay(gain(1), json!({"shield":{"uses":1}}))]));
        assert_eq!(end(w).0, expected, "{instead}");
    }
}

/// REQ-LOOP-001; CR 104.4b, 603.7b, 615.7: the exact numbers of equal shields and one-shot delayed
/// triggers are kept where the position stops counting them.
#[test]
fn req_loop_001_reserves_hold_what_the_position_caps() {
    let with = |shields: u64, delayed: u64, one_shot: bool| {
        let (mut w, id) = hurt(json!([]));
        for n in 0..shields {
            w.replacements.add(keeps(n + 1, id)).expect("effect");
        }
        let ability = json!({"kind":"TRIGGERED","abilityId":"d","trigger":{"mode":"PHASE_STEP",
            "step":"END","whose":{"ref":"CONTROLLER"}},"effect":[gain(1)]});
        for _ in 0..delayed {
            let ability = serde_json::from_value(ability.clone()).expect("ability");
            let fineprint_dsl::ability::AbilityAST::Triggered(ability) = ability else {
                panic!("not a trigger");
            };
            let all = &mut w.play.hooks.flow.delayed;
            all.register(id, P1, ability, BTreeMap::new(), one_shot);
        }
        let counts: Vec<u64> = w.reserves().into_values().collect();
        (counts, w.loop_position())
    };
    assert_eq!(with(0, 0, true).0, [0; 0]);
    assert_eq!(with(32, 32, true).0, [0; 0]);
    assert_eq!(with(33, 0, true).0, [33]);
    assert_eq!(with(40, 35, true).0.len(), 2);
    // One with a duration isn't used up.
    assert_eq!(with(0, 40, false).0, [0; 0]);
    assert_eq!(with(40, 40, true).1, with(39, 38, true).1);

    // Fewer of them than before is no repeat, as many or more is.
    let (w, _) = hurt(json!([]));
    let mut d = LoopDetector::new(LoopConfig::new(20).expect("budget"));
    let position = w.loop_position();
    let mut left = |n: Option<u64>| {
        d.set_reserves(n.map(|n| (vec![1], n)).into_iter().collect());
        d.observe(&w.game, &position).expect("observed")
    };
    for n in [Some(35), Some(34), Some(33), None] {
        assert_eq!(left(n), LoopVerdict::Continue, "{n:?}");
    }
    assert!(matches!(left(Some(33)), LoopVerdict::MandatoryLoop(draw)
        if (draw.first_seen_step, draw.repeated_at_step) == (3, 4)));
}

/// REQ-LOOP-001; CR 104.4b, 733.6: a player who is asked can stop the chain, so it never becomes a
/// draw, also when the same answers are replayed.
#[test]
fn req_loop_001_an_optional_replacement_is_no_draw() {
    for answer in [ChoiceResponse::Yes, ChoiceResponse::No] {
        let (w, _) = hurt(json!([stay(gain(1), json!({"optional":true}))]));
        let mut session = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
            c.loops = Some(LoopDetector::new(LoopConfig::new(60).expect("budget")));
            settle_before_priority(w, c).map(|_| ())
        })
        .expect("starts");
        for asked in 0..8 {
            let Some(q) = session.pending() else {
                assert_eq!((asked, &answer), (1, &ChoiceResponse::No));
                break;
            };
            let id = q.request_id;
            session.submit(id, answer.clone()).expect("accepted");
        }
        assert_eq!(session.pending().is_some(), answer == ChoiceResponse::Yes);
    }
}

/// "The next time `id` would change zones, it doesn't."
fn keeps(n: u64, id: ObjectId) -> ReplacementEffect {
    let mut matcher = EventMatcher::new(BusEventKind::ZoneChange);
    matcher.affected_object = Some(id);
    let key = fineprint_base::ids::EffectId::new(n);
    ReplacementEffect::new(key, matcher, Action::Instead(vec![]))
        .with_shield(Shield::Uses(1))
        .with_description("stay".to_owned())
}

/// REQ-LOOP-001; CR 104.4b, 616.1: a chain that uses up more than 32 equal one-use replacements
/// ends by itself, so it is no draw. Whenever two or more of them could apply, a player chooses.
#[test]
fn req_loop_001_equal_shields_run_out() {
    let (mut w, id) = hurt(json!([]));
    for n in 0..40 {
        w.replacements.add(keeps(n + 1, id)).expect("effect");
    }
    let mut c = ChoiceContext::auto_default();
    c.loops = Some(LoopDetector::new(LoopConfig::new(100).expect("budget")));
    settle_before_priority(&mut w, &mut c).expect("settles");
    let asked = c.next_request_id().get() - ChoiceContext::auto_default().next_request_id().get();
    assert_eq!(asked, 39, "one question for each but the last");
    assert!(w.game_over.is_none(), "{:?}", w.game_over);
    assert!(!w.play.loop_paused);
    assert!(w.replacements.is_empty());
    assert_eq!(w.zones.len(ZoneId::Graveyard(P1)), 1);
}

/// REQ-LOOP-001, REQ-EVENT-002; CR 104.4b, 603.3b, 603.7b: more than 32 equal one-shot delayed
/// triggers all trigger on the same event, so no chain uses them up one by one.
#[test]
fn req_loop_001_req_event_002_equal_delayed_triggers_fire_together() {
    let (mut w, id) = hurt(json!([
        {"kind":"REPLACEMENT","abilityId":"stay",
            "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
            "replaceWith":[{"op":"INSTEAD","instructions":[
                {"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}]}]}]));
    let mut c = ChoiceContext::auto_default();
    let delayed: Instruction = serde_json::from_value(json!({"op":"CREATE_DELAYED_TRIGGER",
            "oneShot":true,"trigger":{"mode":"EVENT","event":{"kind":"LIFE_LOST",
                "subject":{"players":"ALL_PLAYERS"}}},"effect":[gain(1)]}))
    .expect("instruction");
    for _ in 0..40 {
        w.instruction(&mut c, &environment::context(P1, id), &delayed)
            .expect("registered");
    }
    w.sba_pass(&mut c).expect("passes");
    assert_eq!(w.play.waiting.len(), 40);
    assert!(w.play.hooks.flow.delayed.is_empty());
    settle_before_priority(&mut w, &mut c).expect("settles");
    assert_eq!(w.game_over.expect("over").losers, [P1]);
}

/// REQ-LOOP-001; CR 104.4b: only life gains and counters may be logged. A chain that also does
/// something else is no draw, even if that leaves the position as it was.
#[test]
fn req_loop_001_another_event_in_the_chain_is_no_draw() {
    let turn = |action: &str| json!({"op":"TAP_OR_UNTAP","objects":me(),"action":action});
    for (body, expected) in [
        (json!([turn("TAP"), turn("UNTAP"), gain(1)]), End::Pause),
        (json!([gain(1)]), End::Draw),
    ] {
        let instead = json!({"op":"REPEAT","times":lit(1),"body":body});
        assert_eq!(chain(json!([stay(instead, json!({}))])), expected, "{body}");
    }
}

/// REQ-LOOP-001; CR 104.4b, 122.4: the checks themselves read a counter with a limit, whatever
/// its kind and wherever it is.
#[test]
fn req_loop_001_a_counter_limit_elsewhere_prevents_the_draw() {
    for (limited, expected) in [(true, End::Pause), (false, End::Draw)] {
        let (mut w, _) = hurt(json!([stay(gain(1), json!({}))]));
        let other = permanent(&mut w, json!([]));
        if limited {
            let limits = BTreeMap::from([("test".to_owned(), 5)]);
            w.sba_env.counter_limits.insert(other, limits);
        }
        assert_eq!(end(w).0, expected, "limited: {limited}");
    }
}

/// How the chain of a creature that gains 1 life ends in a world changed by `edit`.
fn gaining(edit: impl FnOnce(&mut World, Timestamp)) -> End {
    let (mut w, _) = hurt(json!([stay(gain(1), json!({}))]));
    let timestamp = w.game.issue_timestamp().expect("timestamp");
    edit(&mut w, timestamp);
    end(w).0
}

const STATIC: EffectOrigin = EffectOrigin::Static { granted_at: None };

/// How the gain-1 chain ends beside a live effect on objects.
fn beside(layer: Layer, affected: Affected, modification: LayerModification) -> End {
    gaining(|w, timestamp| {
        let effect = ContinuousEffect {
            source: None,
            controller: P1,
            timestamp,
            layer,
            is_cda: false,
            origin: STATIC,
            affected,
            modification,
        };
        w.game.register_effect(effect, None).expect("registers");
    })
}

/// REQ-LOOP-001; CR 104.4b, 611.3a: a live effect whose set of objects depends on a life total.
#[test]
fn req_loop_001_a_live_effect_whose_objects_read_life_prevents_the_draw() {
    for (number, expected) in [(my_life(), End::Pause), (lit(1), End::Draw)] {
        let mut selector = compare(number, "GE", 1000);
        selector["zones"] = json!(["BATTLEFIELD"]);
        let affected = Affected::Selector(serde_json::from_value(selector).expect("selector"));
        let nothing = LayerModification::ModifyPt {
            power: 0,
            toughness: 0,
        };
        assert_eq!(beside(Layer::L7c, affected, nothing), expected);
    }
}

/// REQ-LOOP-001; CR 104.4b, 611.2c: a live effect that gives an ability which reads a life total.
/// It affects no object, so that only the effect itself shows the ability.
#[test]
fn req_loop_001_a_live_effect_that_gives_a_reader_prevents_the_draw() {
    let reads = json!({"condition":compare(my_life(), "GE", 1000)});
    for (extra, expected) in [(reads, End::Pause), (json!({}), End::Draw)] {
        let ability = serde_json::from_value(rule("MAX_HAND_SIZE", extra)).expect("ability");
        let gives = LayerModification::AddAbility(ability);
        let nobody = Affected::Objects([].into());
        assert_eq!(beside(Layer::L6, nobody, gives), expected);
    }
}

/// How the gain-1 chain ends beside an effect that `register` adds, first to the effects of
/// resolved abilities, then to the injected ones. For each: with a selector of players that reads
/// memory, with a parameter that reads a life total, and with neither.
fn beside_post(
    register: impl Fn(&mut PostLayerEffects, Timestamp, PlayerAffected, Value),
) -> [[End; 3]; 2] {
    let players = |r: Value| PlayerAffected::Selector(serde_json::from_value(r).expect("players"));
    let controller = json!({"ref":"CONTROLLER"});
    [false, true].map(|injected| {
        [
            (json!({"ref":"REMEMBERED","key":"p"}), lit(1)),
            (controller.clone(), my_life()),
            (controller.clone(), lit(1)),
        ]
        .map(|(selector, number)| {
            gaining(|w, timestamp| {
                let post = if injected {
                    &mut w.play.injected_layers
                } else {
                    &mut w.play.hooks.flow.post
                };
                register(post, timestamp, players(selector), number);
            })
        })
    })
}

/// REQ-LOOP-001; CR 104.4b, 613.10: a live effect on players that reads, by its players or by
/// what it does.
#[test]
fn req_loop_001_a_player_effect_that_reads_prevents_the_draw() {
    let ends = beside_post(|post, timestamp, affected, number| {
        let modification = json!({"op":"TEST_PLAYER_OP","amount":number});
        let effect = PlayerPassEffect {
            source: None,
            controller: P1,
            timestamp,
            origin: STATIC,
            affected,
            modification: serde_json::from_value(modification).expect("modification"),
        };
        post.register_player(EffectId::new(0), effect)
            .expect("registers");
    });
    assert_eq!(ends, [[End::Pause, End::Pause, End::Draw]; 2]);
}

/// REQ-LOOP-001; CR 104.4b, 613.11: a live effect on the rules that reads, by its players or by
/// what it does.
#[test]
fn req_loop_001_a_rule_effect_that_reads_prevents_the_draw() {
    let ends = beside_post(|post, timestamp, players, number| {
        let modification = json!({"type":"RULE","kind":"MAX_HAND_SIZE","amount":number});
        let effect = RuleEffect {
            source: None,
            controller: P1,
            timestamp,
            origin: STATIC,
            players,
            modification: serde_json::from_value(modification).expect("modification"),
        };
        post.register_rule(EffectId::new(0), effect)
            .expect("registers");
    });
    assert_eq!(ends, [[End::Pause, End::Pause, End::Draw]; 2]);
}

/// REQ-LOOP-001; CR 104.4b: a registered replacement effect that applies only while an object has
/// a counter of the kind that grows, even if it never applies.
#[test]
fn req_loop_001_a_replacement_that_requires_the_counter_prevents_the_draw() {
    for (kind, expected) in [("charge", End::Pause), ("test", End::Draw)] {
        let (mut w, id) = hurt(json!([stay(put("charge", me()), json!({}))]));
        let mut matcher = EventMatcher::new(BusEventKind::Draw);
        matcher.requires_counter = Some((id, kind.to_owned()));
        let effect = ReplacementEffect::new(EffectId::new(1), matcher, Action::Skip);
        w.replacements.add(effect).expect("effect");
        assert_eq!(end(w).0, expected, "{kind}");
    }
}

/// The same world where nothing can be a draw by growing numbers, because of an unrelated limit
/// on counters (CR 122.4): how the chain really ends.
fn end_undetected(mut w: World) -> End {
    let other = permanent(&mut w, json!([]));
    let limits = BTreeMap::from([("test".to_owned(), 5)]);
    w.sba_env.counter_limits.insert(other, limits);
    end(w).0
}

/// The world of [`hurt`] with this card type and subtype instead of a creature, and no damage.
fn typed(abilities: Value, card_type: &str, subtype: &str) -> (World, ObjectId) {
    let (mut w, id) = hurt(abilities);
    w.events.markers_mut().clear_all_damage();
    retype(&mut w, id, card_type, subtype);
    (w, id)
}

fn retype(w: &mut World, id: ObjectId, card_type: &str, subtype: &str) {
    let card = w.zones.object(id).expect("object").card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&card);
    let face = &mut def.expect("definition").faces[0];
    face.card_types = vec![card_type.into()];
    face.subtypes = vec![subtype.into()];
}

fn counters(w: &mut World, id: ObjectId, kind: &str, amount: i64) {
    w.execute_one(crate::events::GameEvent::AddCounters {
        target: crate::events::CounterTarget::Object(id),
        kind: kind.into(),
        amount,
    })
    .expect("counters");
}

/// "Whenever a player gains life, if you have `n` or more life, exile this."
fn leaves_at(id: &str, n: i64) -> Value {
    json!({"kind":"TRIGGERED","abilityId":id,"interveningIf":compare(my_life(), "GE", n),
        "trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED",
            "subject":{"players":"ALL_PLAYERS"}}},
        "effect":[{"op":"MOVE","objects":me(),"toZone":"EXILE"}]})
}

/// The same trigger as a delayed one of `source`.
fn delay(w: &mut World, source: ObjectId, id: &str, n: i64) {
    let ability = serde_json::from_value(leaves_at(id, n)).expect("ability");
    let fineprint_dsl::ability::AbilityAST::Triggered(ability) = ability else {
        panic!("not a trigger");
    };
    let all = &mut w.play.hooks.flow.delayed;
    all.register(source, P1, ability, BTreeMap::new(), true);
}

/// Where the trigger of a permanent comes from.
#[derive(Clone, Copy, Debug)]
enum From {
    Printed,
    Granted,
    Delayed,
}

/// The chain that a trigger with a condition ends: it reaches the condition, and then the trigger
/// is on the stack.
fn assert_spared(all: &[From], world: impl Fn(From, i64) -> World) {
    for &from in all {
        for n in [23, 30] {
            let w = world(from, n);
            assert_eq!(end_undetected(w.clone()), End::Itself, "{from:?} {n}");
            let (over, w) = end(w);
            assert_eq!((over, life(&w, P1)), (End::Itself, n), "{from:?} {n}");
            assert_eq!(w.play.stack.len(), 1, "{from:?} {n}");
        }
    }
}

/// "This has `ability`", from another permanent.
fn grant(w: &mut World, subtype: &str, ability: &Value) {
    let gives = json!([{"kind":"STATIC","abilityId":"gives","effects":[{"type":"CHAR","layer":"6",
        "affected":{"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":subtype}},
        "modification":{"op":"ADD_ABILITY","ability":ability}}]}]);
    permanent(w, gives);
    for id in w.permanents.ids() {
        let entered = crate::layers::StampReason::EntersZone;
        w.game.stamp_object(id, entered).expect("stamp");
    }
    w.rebuild_statics().expect("statics");
}

/// REQ-LOOP-001; CR 104.4b, 704.5v, 310.7, 704.3: a Siege with defense 0 stays while an ability of
/// its own that triggered hasn't left the stack, so such a trigger ends the chain, wherever the
/// ability comes from.
#[test]
fn req_loop_001_a_trigger_that_spares_a_siege_is_no_draw() {
    assert_spared(&[From::Printed, From::Granted, From::Delayed], |from, n| {
        let mut all = vec![stay(gain(1), json!({}))];
        if let From::Printed = from {
            all.push(leaves_at("end", n));
        }
        let (mut w, id) = typed(json!(all), "Battle", "Siege");
        match from {
            From::Printed => {}
            From::Granted => grant(&mut w, "Siege", &leaves_at("end", n)),
            From::Delayed => delay(&mut w, id, "end", n),
        }
        w
    });
}

/// REQ-LOOP-001, REQ-SBA-001; CR 104.4b, 704.5s, 715.2d: only a chapter ability of a Saga that
/// hasn't left the stack keeps it. Another trigger with the same ability id doesn't, so it never
/// gets a chance to end the chain. Here the chapter ability is printed after it, or granted.
#[test]
fn req_loop_001_a_trigger_with_the_id_of_a_chapter_does_not_spare_a_saga() {
    let chapter = json!({"kind":"TRIGGERED","abilityId":"end","trigger":{"mode":"EVENT","event":{
        "kind":"COUNTERS_PUT","subject":me(),"filters":{"chapter":1}}},"effect":[gain(1)]});
    for from in [From::Printed, From::Granted] {
        let mut all = vec![stay(gain(1), json!({})), leaves_at("end", 23)];
        if let From::Printed = from {
            all.push(chapter.clone());
        }
        let (mut w, id) = typed(json!(all), "Enchantment", "Saga");
        if let From::Granted = from {
            grant(&mut w, "Saga", &chapter);
        }
        counters(&mut w, id, "lore", 1);
        w.play.waiting.clear();
        let (over, w) = end(w);
        assert_eq!(over, End::Pause, "{from:?}");
        assert!(w.play.stack.is_empty(), "{from:?}");
        assert!(life(&w, P1) > 23, "{from:?}: the trigger only waits");
        assert!(w.zones.contents(ZoneId::Battlefield).contains(&id));
    }
}

/// REQ-LOOP-001; CR 104.4b, 704.5s, 704.5v, 704.5w: battles with defense and Sagas that aren't
/// complete are no reason to go on.
#[test]
fn req_loop_001_other_battles_and_sagas_are_a_draw() {
    let chapter = json!([{"kind":"TRIGGERED","abilityId":"c","trigger":{"mode":"EVENT","event":{
        "kind":"COUNTERS_PUT","subject":me(),"filters":{"chapter":3}}},"effect":[gain(1)]}]);
    for (abilities, card_type, subtype, kind, amount) in [
        (json!([]), "Battle", "Siege", "defense", 1),
        (json!([]), "Battle", "Siege", "defense", 3),
        (json!([]), "Battle", "Test", "defense", 1),
        (chapter, "Enchantment", "Saga", "lore", 2),
        (json!([]), "Enchantment", "Saga", "lore", 1),
        (json!([]), "Artifact", "Siege", "test", 1),
    ] {
        let (mut w, _) = hurt(json!([stay(gain(1), json!({}))]));
        let other = permanent(&mut w, abilities);
        retype(&mut w, other, card_type, subtype);
        counters(&mut w, other, kind, amount);
        let (over, w) = end(w);
        assert_eq!(over, End::Draw, "{card_type} {subtype} {kind} {amount}");
        let left = w.zones.contents(ZoneId::Battlefield);
        assert!(left.contains(&other), "{card_type} {subtype}");
    }
}

/// "The number of permanents with 30 or more `kind` counters."
fn rich(kind: &str) -> Value {
    json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_COUNTER","kind":kind,"cmp":"GE",
        "value":lit(30)}})
}

/// REQ-LOOP-001; CR 104.4b, 208.2, 604.3, 704.5f: a printed toughness that counts the counters. No
/// ability shows it.
#[test]
fn req_loop_001_a_printed_toughness_that_reads_ends_the_chain() {
    for (kind, expected) in [("charge", End::Itself), ("test", End::Draw)] {
        let (mut w, id) = hurt(json!([stay(put("charge", me()), json!({}))]));
        w.events.markers_mut().clear_all_damage();
        let card = w.zones.object(id).expect("object").card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card);
        def.expect("definition").faces[0].toughness =
            Some(serde_json::from_value(rich(kind)).expect("toughness"));
        let (over, w) = end(w);
        assert_eq!(over, expected, "{kind}");
        let left = w.events.markers().counter(id, "charge");
        assert_eq!(left == 30, expected == End::Itself, "{kind}: {left}");
        assert_eq!(w.zones.len(ZoneId::Graveyard(P1)), 0);
    }
}

/// REQ-LOOP-001, REQ-CORE-004; CR 104.4b, 208.2, 604.3: a card whose power counts the counters, by
/// an ability or as printed. Where the players may not see it, whoever asks for a power reads it,
/// whether or not there is such a card, so that the verdict says nothing about it.
#[test]
fn req_loop_001_req_core_004_the_power_of_a_card_elsewhere_ends_the_chain() {
    let power = json!({"pred":"POWER","cmp":"GE","value":lit(1)});
    let land = json!({"pred":"IS_LAND"});
    for (zone, name, face_down) in [
        (ZoneKind::Hand, "HAND", false),
        (ZoneKind::Library, "LIBRARY", false),
        (ZoneKind::Exile, "EXILE", true),
        (ZoneKind::Exile, "EXILE", false),
        (ZoneKind::Graveyard, "GRAVEYARD", false),
    ] {
        for printed in [false, true] {
            let world = |asks: &Value, there: bool| {
                // It stays while no artifact with power 1 or more (or no land) is in that zone.
                let artifact = json!({"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
                let none =
                    json!({"COUNT":{"zones":[name],"op":"AND","conditions":[artifact, asks]}});
                let condition = json!({"condition":compare(none, "EQ", 0)});
                let (mut w, _) = hurt(json!([stay(put("charge", me()), condition)]));
                let mut def = w.defs.values().next().expect("definition").clone();
                let face = &mut def.faces[0];
                face.card_types = vec!["Creature".into(), "Artifact".into()];
                let amount = if there { rich("charge") } else { lit(0) };
                let cda = json!([{"kind":"STATIC","abilityId":"cda","effects":[{"type":"CHAR",
                    "layer":"7a","isCDA":true,"affected":me(),
                    "modification":{"op":"SET_BASE_PT","power":amount,"toughness":1}}]}]);
                let abilities = if printed { json!([]) } else { cda };
                face.abilities = serde_json::from_value(abilities).expect("abilities");
                let base = if printed { amount } else { lit(0) };
                face.power = Some(serde_json::from_value(base).expect("power"));
                let card = w.game.issue_card_id().expect("card");
                Arc::make_mut(&mut w.defs).insert(card, def);
                let mut to = MoveRequest::new(zone);
                to.face_down = face_down;
                w.zones.create_object(&mut w.ids, card, P1, to).expect("id");
                w
            };
            let row = format!("{name} face down: {face_down} printed: {printed}");
            let hidden = face_down || matches!(zone, ZoneKind::Hand | ZoneKind::Library);
            let w = world(&power, true);
            assert_eq!(end_undetected(w.clone()), End::Itself, "{row}");
            assert_eq!(end(w).0, End::Itself, "{row}");
            let without = if hidden { End::Pause } else { End::Draw };
            assert_eq!(end(world(&power, false)).0, without, "{row}");
            if hidden {
                assert_eq!(end(world(&land, true)).0, End::Draw, "{row}");
            }
        }
    }
}

/// "If a player would draw a card, you gain `n` life instead", as an ability that functions in
/// `zones`.
fn instead_of_drawing(n: &Value, zones: &Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":"other","functionsIn":zones,
        "match":{"event":"DRAWN","affected":{"players":"ALL_PLAYERS"}},
        "replaceWith":[{"op":"INSTEAD","instructions":[
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":n}]}]})
}

/// REQ-LOOP-001; CR 104.4b, 113.6, 614.1: an ability that reads a life total prevents the draw
/// wherever it functions, and so does an injected one.
#[test]
fn req_loop_001_a_reader_outside_the_battlefield_prevents_the_draw() {
    for (n, expected) in [(my_life(), End::Pause), (lit(1), End::Draw)] {
        for (zone, name) in [
            (ZoneKind::Stack, "STACK"),
            (ZoneKind::Command, "COMMAND"),
            (ZoneKind::Exile, "EXILE"),
            (ZoneKind::Graveyard, "GRAVEYARD"),
        ] {
            let (mut w, _) = hurt(json!([stay(gain(1), json!({}))]));
            let mut def = w.defs.values().next().expect("definition").clone();
            let all = json!([instead_of_drawing(&n, &json!([name]))]);
            def.faces[0].abilities = serde_json::from_value(all).expect("abilities");
            let card = w.game.issue_card_id().expect("card");
            Arc::make_mut(&mut w.defs).insert(card, def);
            let to = MoveRequest::new(zone);
            w.zones.create_object(&mut w.ids, card, P1, to).expect("id");
            assert_eq!(end(w).0, expected, "{name}");
        }
        let (mut w, id) = hurt(json!([stay(gain(1), json!({}))]));
        let a = instead_of_drawing(&n, &json!(["BATTLEFIELD"]));
        let a = serde_json::from_value(a).expect("replacement");
        w.play.injected_replacements.push((id, P1, a));
        assert_eq!(end(w).0, expected, "injected");
    }
}

/// REQ-LOOP-001; CR 104.4b: a rule elsewhere with a free-form parameter that names a life total or
/// that nothing decodes.
#[test]
fn req_loop_001_a_parameter_that_may_read_prevents_the_draw() {
    for (value, expected) in [
        (json!({"foo":1}), End::Pause),
        (json!("LIFE_TOTAL"), End::Pause),
        (json!("TEST"), End::Draw),
        (json!(1), End::Draw),
    ] {
        let (mut w, _) = hurt(json!([stay(gain(1), json!({}))]));
        let effects = json!([{"type":"RULE","kind":"MAX_HAND_SIZE","zzz":value}]);
        permanent(
            &mut w,
            json!([rule("MAX_HAND_SIZE", json!({"effects":effects}))]),
        );
        assert_eq!(end(w).0, expected, "{value}");
    }
}

/// REQ-LOOP-001; CR 104.4b, 704.3: a trigger that begins to wait makes another position. The draw
/// comes only when what waits has come back too.
#[test]
fn req_loop_001_the_draw_waits_for_new_triggers() {
    let drawn_at = |abilities| {
        let (over, w) = end(hurt(abilities).0);
        assert_eq!(over, End::Draw);
        life(&w, P1)
    };
    let plain = drawn_at(json!([stay(gain(1), json!({}))]));
    let trigger = leaves_at("end", plain);
    assert!(drawn_at(json!([stay(gain(1), json!({})), trigger])) > plain);
}

/// REQ-LOOP-001, REQ-CORE-004; CR 104.4b, 708.2: what a face-down permanent has on its face doesn't
/// change the verdict, which would tell the players about it.
#[test]
fn req_loop_001_req_core_004_a_face_down_reader_changes_no_verdict() {
    for (face_down, expected) in [(true, End::Draw), (false, End::Pause)] {
        let (mut w, _) = hurt(json!([stay(gain(1), json!({}))]));
        let reads = instead_of_drawing(&my_life(), &json!(["BATTLEFIELD"]));
        let other = permanent(&mut w, json!([reads]));
        if face_down {
            w.permanents.set_face_down(other, true).expect("status");
            w.set_face_down_profile(other, "DEFAULT").expect("profile");
        }
        assert_eq!(end(w).0, expected, "face down: {face_down}");
    }
}

/// REQ-CORE-004, REQ-LOOP-001; CR 104.4b, 702.184a, 708.2, 708.2a, 722.2a: charge counters have a
/// meaning on a station card, but a face-down permanent has no station ability. Two worlds that
/// differ only in the face-down card end alike.
#[test]
fn req_core_004_a_face_down_station_card_changes_no_verdict() {
    use fineprint_dsl::card::LayoutBehavior;
    let verdict = |station: bool, face_down: bool, kind: &str| {
        let on = json!({"zones":["BATTLEFIELD"]});
        let (mut w, _) = hurt(json!([stay(put(kind, on), json!({}))]));
        let other = permanent(&mut w, json!([]));
        let card = w.zones.object(other).expect("object").card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card);
        let def = def.expect("definition");
        if station {
            def.layout = LayoutBehavior::Station;
        }
        if face_down {
            w.permanents.set_face_down(other, true).expect("status");
            w.set_face_down_profile(other, "DEFAULT").expect("profile");
        }
        let (over, w) = end(w);
        let row = format!("station: {station} face down: {face_down} {kind}");
        assert!(w.events.markers().counter(other, kind) > 0, "{row}");
        over
    };
    for face_down in [true, false] {
        for kind in ["charge", "quest"] {
            for station in [false, true] {
                let expected = if station && !face_down && kind == "charge" {
                    End::Pause
                } else {
                    End::Draw
                };
                let row = format!("station: {station} face down: {face_down} {kind}");
                assert_eq!(verdict(station, face_down, kind), expected, "{row}");
            }
        }
    }
}

/// Where a card is that not every player can look at.
#[derive(Clone, Copy, Debug)]
enum Hidden {
    /// CR 708.2a.
    Permanent,
    /// CR 701.58a.
    Cloaked,
    /// Under a face-up component (CR 731.2e).
    Component,
    /// Put onto the battlefield by a move that gives it no characteristics.
    Bare,
    /// CR 402.3, 401.2.
    In(ZoneKind),
    /// CR 406.3, and wherever else a move can put a card face down.
    FaceDownIn(ZoneKind),
}

/// The chain `instead` with the card `def` of player 1 in the place `at`.
fn with_hidden(
    at: Hidden,
    instead: &Value,
    edit: &dyn Fn(&mut fineprint_dsl::card::CardDefinitionDSL),
) -> World {
    let (mut w, _) = hurt(json!([stay(instead.clone(), json!({}))]));
    let mut def = w.defs.values().next().expect("definition").clone();
    def.faces[0].abilities.clear();
    let plain = def.clone();
    edit(&mut def);
    let card = w.game.issue_card_id().expect("card");
    Arc::make_mut(&mut w.defs).insert(card, def);
    let zone = match at {
        Hidden::In(zone) | Hidden::FaceDownIn(zone) => zone,
        _ => ZoneKind::Battlefield,
    };
    let mut to = MoveRequest::new(zone);
    to.face_down = !matches!(at, Hidden::In(_));
    let id = w.zones.create_object(&mut w.ids, card, P1, to).expect("id");
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, P1, 0).expect("enters");
        w.permanents.set_face_down(id, true).expect("status");
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .expect("stamp");
    }
    match at {
        Hidden::Permanent => w.set_face_down_profile(id, "DEFAULT").expect("profile"),
        Hidden::Cloaked => w.set_face_down_profile(id, "CLOAK").expect("profile"),
        Hidden::Component => {
            w.set_face_down_profile(id, "DEFAULT").expect("profile");
            let top = w.game.issue_card_id().expect("card");
            Arc::make_mut(&mut w.defs).insert(top, plain);
            let to = MoveRequest::new(ZoneKind::Stack);
            let spell = w.zones.create_object(&mut w.ids, top, P1, to).expect("id");
            assert_eq!(w.merge(spell, id, true).expect("merges"), id);
            assert!(!w.permanents.get(id).expect("held").status().face_down);
        }
        Hidden::Bare | Hidden::In(_) | Hidden::FaceDownIn(_) => {}
    }
    w.rebuild_statics().expect("statics");
    w
}

/// REQ-CORE-004, REQ-LOOP-001; CR 104.4b, 400.2, 406.3a, 708.2, 731.2e: two worlds that differ only
/// in a card that players can't look at end alike, whatever the card is.
#[test]
fn req_core_004_no_hidden_card_changes_a_verdict() {
    use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};
    fn abilities(def: &mut CardDefinitionDSL, all: Value) {
        def.faces[0].abilities = serde_json::from_value(all).expect("abilities");
    }
    type Edit = Box<dyn Fn(&mut CardDefinitionDSL)>;
    let everywhere = json!([
        "BATTLEFIELD",
        "HAND",
        "LIBRARY",
        "GRAVEYARD",
        "EXILE",
        "STACK",
        "COMMAND"
    ]);
    let cards: Vec<(&str, Edit)> = vec![
        (
            "station layout",
            Box::new(|d| d.layout = LayoutBehavior::Station),
        ),
        (
            "station keyword",
            Box::new(|d| {
                let station = json!({"kind":"KEYWORD","abilityId":"s","keyword":"STATION"});
                abilities(d, json!([station]));
            }),
        ),
        (
            "replacement that reads",
            Box::new(move |d| {
                abilities(d, json!([instead_of_drawing(&my_life(), &everywhere)]));
            }),
        ),
        (
            "rule that reads",
            Box::new(|d| {
                let reads = json!({"condition":compare(my_life(), "GE", 1000)});
                abilities(d, json!([rule("MAX_HAND_SIZE", reads)]));
            }),
        ),
        (
            "static ability that gives a reader",
            Box::new(|d| {
                let reads = json!({"condition":compare(my_life(), "GE", 1000)});
                let gives = json!({"kind":"STATIC","abilityId":"gives","effects":[{
                    "type":"CHAR","layer":"6",
                    "affected":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},
                    "modification":{"op":"ADD_ABILITY","ability":rule("MAX_HAND_SIZE", reads)}}]});
                abilities(d, json!([gives]));
            }),
        ),
        (
            "static ability for objects with a counter",
            Box::new(|d| {
                let gives = json!({"kind":"STATIC","abilityId":"gives","effects":[{
                    "type":"CHAR","layer":"6","affected":{"zones":["BATTLEFIELD"],
                        "pred":"HAS_COUNTER","kind":"charge","cmp":"GE","value":lit(1000)},
                    "modification":{"op":"ADD_KEYWORD","keyword":"FLYING"}}]});
                abilities(d, json!([gives]));
            }),
        ),
        (
            "printed size that reads",
            Box::new(|d| {
                d.faces[0].power = Some(serde_json::from_value(rich("charge")).expect("power"));
            }),
        ),
        (
            "Siege",
            Box::new(|d| {
                d.faces[0].card_types = vec!["Battle".into()];
                d.faces[0].subtypes = vec!["Siege".into()];
            }),
        ),
    ];
    use Hidden::{Bare, Cloaked, Component, FaceDownIn, In, Permanent};
    // The ward of a cloaked permanent reads no number (CR 702.21a). A move that gives a face-down permanent no characteristics leaves it with those of its card,
    // and a replacement ability of a face-down card in a graveyard functions. There both pause.
    let places = [
        (Permanent, "BATTLEFIELD", End::Draw),
        (Cloaked, "BATTLEFIELD", End::Draw),
        (Component, "BATTLEFIELD", End::Draw),
        (Bare, "BATTLEFIELD", End::Pause),
        (In(ZoneKind::Hand), "HAND", End::Draw),
        (In(ZoneKind::Library), "LIBRARY", End::Draw),
        (FaceDownIn(ZoneKind::Exile), "EXILE", End::Draw),
        (FaceDownIn(ZoneKind::Command), "COMMAND", End::Draw),
        (FaceDownIn(ZoneKind::Stack), "STACK", End::Draw),
        (FaceDownIn(ZoneKind::Graveyard), "GRAVEYARD", End::Pause),
    ];
    let mut wrong = Vec::new();
    for (at, name, expected) in places {
        for (what, instead) in [
            ("life", gain(1)),
            ("charge", put("charge", json!({"zones":[name]}))),
        ] {
            let mut check = |card: &str, edit: &dyn Fn(&mut CardDefinitionDSL)| {
                let (over, w) = end(with_hidden(at, &instead, edit));
                assert!(w.events.log().len() > 1, "{at:?}, {what}, {card}: no chain");
                if over != expected {
                    wrong.push(format!("{at:?}, {what}, {card}: {over:?}"));
                }
            };
            check("ordinary", &|_| {});
            for (card, edit) in &cards {
                // With the characteristics of its card, a Siege without defense is put into the
                // graveyard at once (CR 704.5v), and nothing is hidden any more.
                if !(matches!(at, Bare) && *card == "Siege") {
                    check(card, edit);
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// REQ-LOOP-001, REQ-CORE-004; CR 104.4b, 404.2, 614.1, 708.2a: a card that a MOVE instruction puts
/// face down into a graveyard is face up there, and its replacement ability ends the chain at 30
/// life. On the battlefield it has the characteristics of a face-down permanent and reads nothing,
/// so the chain is a draw.
#[test]
fn req_loop_001_req_core_004_a_reader_moved_face_down_reads_only_where_it_is_face_up() {
    let exiles = |zone: &str| {
        json!({"kind":"REPLACEMENT","abilityId":"exiles","functionsIn":[zone],
            "isSelfReplacement":true,"condition":compare(my_life(), "GE", 30),
            "match":{"event":"ZONE_CHANGE","filters":{"to":"GRAVEYARD"},
                "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}},
            "replaceWith":[{"op":"INSTEAD","instructions":[{"op":"MOVE","toZone":"EXILE",
                "objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}]}]})
    };
    for (name, undetected, expected) in [
        ("GRAVEYARD", End::Itself, End::Itself),
        ("BATTLEFIELD", End::Pause, End::Draw),
    ] {
        let (mut w, chain) = hurt(json!([stay(gain(1), json!({}))]));
        let mut def = w.defs.values().next().expect("definition").clone();
        def.faces[0].abilities = serde_json::from_value(json!([exiles(name)])).expect("abilities");
        let card = w.game.issue_card_id().expect("card");
        Arc::make_mut(&mut w.defs).insert(card, def);
        let to = MoveRequest::new(ZoneKind::Exile);
        w.zones.create_object(&mut w.ids, card, P1, to).expect("id");
        let moves: Instruction = serde_json::from_value(json!({"op":"MOVE",
            "objects":{"zones":["EXILE"]},"toZone":name,"faceDown":true}))
        .expect("instruction");
        let w = super::host_tests::with_choices(w, move |w, c| {
            let ctx = environment::context(P1, chain);
            crate::effects::execute_zone_instruction(w, c, &ctx, &moves).expect("moves");
            w.clone()
        });
        let id = w.zones.object_of_card(card).expect("moved");
        let hidden = ["BATTLEFIELD"].contains(&name);
        assert_eq!(w.is_face_down(id), hidden, "{name}");
        assert_eq!(w.play.face_down_effects.contains_key(&id), hidden, "{name}");
        assert_eq!(end_undetected(w.clone()), undetected, "{name}");
        let (over, w) = end(w);
        assert_eq!(over, expected, "{name}");
        assert_eq!(life(&w, P1) == 30, over == End::Itself, "{name}");
    }
}

/// The effects whose source is turned face down.
#[derive(Clone, Copy, Debug)]
enum Gives {
    /// An ability that reads a life total, to no object: only the effect itself shows it.
    Ability,
    /// The toughness that the creature of the chain lacks, at 30 charge counters.
    CopiedToughness,
    /// +0/+1 to each permanent with 30 charge counters.
    Bonus,
}

/// REQ-LOOP-001, REQ-CORE-004; CR 104.4b, 611.2c, 611.3a, 708.2: turning a permanent face down ends
/// the effects of its printed static abilities, but neither the effect of an ability of it that
/// has resolved nor that of a static ability that something gives it. One that reads the
/// number that grows still prevents the draw, and where it acts, it ends the chain.
///
/// The engine doesn't yet register the effects of a granted static ability, so these are
/// registered directly. The ability they are linked to reads nothing, so that only the effect does.
#[test]
fn req_loop_001_req_core_004_effects_of_a_face_down_source_still_count() {
    use Gives::{Ability, Bonus, CopiedToughness};
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Origin {
        Resolved,
        Granted,
        Printed,
    }
    use Origin::{Granted, Printed, Resolved};
    let world = |origin: Origin, gives: Gives, reads: bool, face_down: bool| {
        let instead = match gives {
            Ability => gain(1),
            CopiedToughness | Bonus => put("charge", me()),
        };
        let (mut w, creature) = hurt(json!([stay(instead, json!({}))]));
        let linked: AbilityAST =
            serde_json::from_value(rule("MAX_HAND_SIZE", json!({}))).expect("ability");
        let printed = if origin == Printed {
            json!([rule("MAX_HAND_SIZE", json!({}))])
        } else {
            json!([])
        };
        let source = permanent(&mut w, printed);
        let count = rich(if reads { "charge" } else { "test" });
        let (layer, affected, modification) = match gives {
            Ability => {
                let condition = json!({"condition":compare(my_life(), "GE", 1000)});
                let extra = if reads { condition } else { json!({}) };
                let ability = serde_json::from_value(rule("MAX_HAND_SIZE", extra));
                (
                    Layer::L6,
                    Affected::Objects([].into()),
                    LayerModification::AddAbility(ability.expect("ability")),
                )
            }
            CopiedToughness => {
                w.events.markers_mut().clear_all_damage();
                let toughness = serde_json::from_value(count).expect("toughness");
                (
                    Layer::L1a,
                    Affected::Objects([creature].into()),
                    LayerModification::ApplyCopyExceptions(vec![
                        crate::layers::CopyException::SetToughness(toughness),
                    ]),
                )
            }
            Bonus => (
                Layer::L7c,
                Affected::Selector(
                    serde_json::from_value(count["COUNT"].clone()).expect("selector"),
                ),
                LayerModification::ModifyPt {
                    power: 0,
                    toughness: 1,
                },
            ),
        };
        let timestamp = w.game.issue_timestamp().expect("timestamp");
        let effect = ContinuousEffect {
            source: Some(source),
            controller: P1,
            timestamp,
            layer,
            is_cda: false,
            origin: match origin {
                Resolved => EffectOrigin::Resolved,
                Granted => EffectOrigin::Static {
                    granted_at: Some(timestamp),
                },
                Printed => STATIC,
            },
            affected,
            modification,
        };
        if origin == Granted {
            let grant = ContinuousEffect {
                source: None,
                layer: Layer::L6,
                origin: EffectOrigin::Resolved,
                affected: Affected::Objects([source].into()),
                modification: LayerModification::AddAbility(linked.clone()),
                ..effect.clone()
            };
            w.game.register_effect(grant, None).expect("grants");
        }
        let link = (origin != Resolved)
            .then(|| crate::state::GeneratingAbility::new(source, linked.clone()));
        let id = w.game.register_effect(effect, link).expect("registers");
        if face_down {
            w.permanents.set_face_down(source, true).expect("status");
            w.set_face_down_profile(source, "DEFAULT").expect("profile");
        }
        (w, creature, id)
    };
    let mut wrong = Vec::new();
    for (origin, gives, face_down, expected) in [
        (Resolved, Ability, true, End::Pause),
        (Resolved, CopiedToughness, true, End::Itself),
        (Granted, Ability, true, End::Pause),
        (Granted, Bonus, true, End::Itself),
        // The permanent doesn't have its printed ability while it is face down.
        (Printed, Ability, true, End::Draw),
        (Printed, Bonus, true, End::Draw),
        (Printed, Ability, false, End::Pause),
        (Printed, Bonus, false, End::Itself),
    ] {
        for (reads, expected) in [(true, expected), (false, End::Draw)] {
            let row = format!("{origin:?} {gives:?}, face down: {face_down}, reads: {reads}");
            let (w, creature, id) = world(origin, gives, reads, face_down);
            let (over, w) = end(w);
            assert!(w.game.effects().get(id).is_some(), "{row}: no effect");
            assert!(w.events.log().len() > 1, "{row}: no chain");
            let charge = w.events.markers().counter(creature, "charge");
            if over != expected || (charge == 30) != (over == End::Itself) {
                wrong.push(format!("{row}: {over:?} at {charge} counters"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[path = "run_budget_tests.rs"]
mod run_budget;
