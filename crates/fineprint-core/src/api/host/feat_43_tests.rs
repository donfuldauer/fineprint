// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Tests of players and objects by most of something, by protector, band, exploit and draw, numbers
//! kept for each player, and changes to mills, counters and speed (REQ-DSL-003, REQ-EVENT-001).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::interp::{EvalContext, InterpEnv, Referent};
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::EventKind;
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

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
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

fn exactly(n: i64) -> Value {
    json!({"LITERAL":n})
}

fn foes() -> Value {
    json!({"ref":"EACH_OPPONENT"})
}

fn myself() -> Value {
    json!({"ref":"SELF"})
}

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

fn sized(affected: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.size","effects":[{"type":"CHAR","layer":"7c",
        "affected":affected,"modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]}])
}

/// An ability that triggers on `event` and carries out `effect`.
fn watcher(event: Value, effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.watch",
        "trigger":{"mode":"EVENT","event":event},"effect":effect}])
}

/// An ability at your end step that carries out `effect`.
fn at_end(effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.end","trigger":{"mode":"PHASE_STEP",
        "step":"END","whose":me()},"effect":effect}])
}

fn replacing(event: &str, affected: Value, change: Value) -> Value {
    json!([{"kind":"REPLACEMENT","abilityId":"test.instead",
        "match":{"event":event,"affected":affected},
        "replaceWith":[{"op":"MODIFY_EVENT","set":change}]}])
}

/// How often the abilities trigger in what `f` does.
fn hears(w: &World, f: impl FnOnce(&mut World)) -> usize {
    let mut w = w.clone();
    let before = w.play.waiting.len();
    f(&mut w);
    w.play.waiting.len() - before
}

/// The value as the controller of `source` works it out.
fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    crate::interp::eval_value(w, &super::environment::context(P1, source), &v).unwrap()
}

/// Whether `id` is among the objects of `zone` for which `test` holds.
fn holds(w: &World, ctx: &EvalContext, zone: &str, test: Value, id: ObjectId) -> bool {
    let mut selector = test;
    selector["zones"] = json!([zone]);
    let selector = serde_json::from_value(selector).unwrap();
    let found = crate::interp::select_objects(w, ctx, &selector).unwrap();
    found.items.contains(&id)
}

/// REQ-DSL-003. CR 310.9. Battles by their protector.
#[test]
fn req_dsl_003_battles_by_protector() {
    let (mut w, source) = main_phase();
    let battle = put(&mut w, P1, ZoneKind::Battlefield, "Battle");
    w.sba_env.set_battle_protector(battle, P2);
    let ctx = super::environment::context(P1, source);
    let of = |player: Value| json!({"pred":"PROTECTED_BY","player":player});
    assert!(holds(&w, &ctx, "BATTLEFIELD", of(foes()), battle));
    assert!(!holds(&w, &ctx, "BATTLEFIELD", of(me()), battle));
    let mut all = of(foes());
    all["zones"] = json!(["BATTLEFIELD"]);
    let step = json!([{"op":"DESTROY","objects":all}]);
    let enters = json!({"kind":"ENTERS","subject":myself()});
    assert!(!refused("Artifact", watcher(enters, step)));
}

/// REQ-LAYER-001. CR 611.3a. A bonus for the creatures of the players who meet a condition.
#[test]
fn req_layer_001_objects_by_a_test_of_their_controller() {
    let test = json!({"pred":"COMPARE","cmp":"GE",
        "lhs":{"PLAYER_ATTR":{"ref":"AFFECTED","attr":"LIFE"}},"rhs":exactly(30)});
    let rich = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"CONTROLLER_MATCHES","matches":test}]});
    round_trip(&json!({"op":"DESTROY","objects":rich}));
    let (mut w, source) = main_phase();
    let [own, other] = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    w.game.player_mut(P2).unwrap().set_life(30);
    let ctx = super::environment::context(P1, source);
    let test = json!({"pred":"CONTROLLER_MATCHES","matches":test});
    assert!(!holds(&w, &ctx, "BATTLEFIELD", test.clone(), own));
    assert!(holds(&w, &ctx, "BATTLEFIELD", test, other));
    assert!(!refused("Enchantment", sized(rich)));
}

/// REQ-DSL-003. CR 608.2h. The player with the most life, whom a tie leaves out.
#[test]
fn req_dsl_003_the_player_with_the_most() {
    let most = json!({"pred":"HAS_MOST","value":{"PLAYER_ATTR":{"ref":"AFFECTED","attr":"LIFE"}}});
    let step = json!({"op":"CHOOSE_FROM","choice":{"kind":"PLAYER","chooser":me(),
        "min":exactly(1),"max":exactly(1),"candidates":{"SELECTOR":most}},"bind":"$p",
        "body":[{"op":"LOSE_LIFE","player":{"ref":"BOUND","var":"$p"},"amount":exactly(1)}]});
    round_trip(&step);
    assert!(!refused("Artifact", at_end(json!([step]))));
    let (mut w, source) = main_phase();
    let mut tied = w.clone();
    run(&mut tied, source, step.clone());
    assert_eq!((life(&tied, P1), life(&tied, P2)), (20, 20));
    w.game.player_mut(P2).unwrap().set_life(25);
    run(&mut w, source, step);
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 24));
}

/// REQ-DSL-003. CR 702.5a. Auras by what they can enchant.
#[test]
fn req_dsl_003_auras_by_what_they_enchant() {
    let (mut w, source) = main_phase();
    let aura = put(&mut w, P1, ZoneKind::Hand, "Enchantment");
    set(
        &mut w,
        aura,
        json!([{"kind":"KEYWORD","abilityId":"test.enchant","keyword":"ENCHANT",
            "params":{"object":{"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}}}]),
    );
    let ctx = super::environment::context(P1, source);
    for (kind, expected) in [("Creature", true), ("Land", false)] {
        let test = json!({"pred":"ENCHANTS","value":{"name":kind}});
        assert_eq!(holds(&w, &ctx, "HAND", test, aura), expected, "{kind}");
    }
}

/// REQ-DSL-003. CR 702.22c. The other creatures of an attacking band.
#[test]
fn req_dsl_003_creatures_banded_with_another() {
    use crate::combat::AttackState;
    use crate::permanent::AttackTarget;
    let (mut w, source) = main_phase();
    let [first, second, third] = [0; 3].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    w.begin_phase(Phase::Combat).unwrap();
    for id in [first, second, third] {
        AttackState::set_attacking(&mut w, id, AttackTarget::Player(P2));
    }
    w.play.combat.bands.push([first, second].into());
    let ctx = named(first)(source);
    let test = json!({"pred":"BANDED_WITH","ref":"BOUND","var":"$it"});
    for (id, expected) in [(first, false), (second, true), (third, false)] {
        let found = holds(&w, &ctx, "BATTLEFIELD", test.clone(), id);
        assert_eq!(found, expected);
    }
}

/// REQ-DSL-003. CR 702.110b. What a creature exploited this turn.
#[test]
fn req_dsl_003_creatures_exploited_by_another() {
    let (mut w, source) = main_phase();
    let [victim, other] = [0; 2].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    w.record_exploit(source, victim);
    assert!(w.play.chronicle.exploited.is_empty(), "nobody asks");
    let count = json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"EXPLOITED_BY","ref":"SELF"}});
    let ability = at_end(json!([gain(count.clone())]));
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    w.record_exploit(source, victim);
    w.record_exploit(other, source);
    assert_eq!(value(&w, source, count.clone()), 1);
    w.play.chronicle.begin_turn();
    assert_eq!(value(&w, source, count), 0);
}

/// REQ-DSL-003. CR 121.1. A card drawn this turn, and not one that came another way.
#[test]
fn req_dsl_003_cards_drawn_this_turn() {
    let (mut w, source) = main_phase();
    let old = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    let top = w.zones.contents(ZoneId::Library(P1))[0];
    let card = w.zones.object(top).unwrap().card;
    let draw = json!({"op":"DRAW","player":me(),"count":exactly(1)});
    run(&mut w, source, draw);
    let new = w.zones.object_of_card(card).unwrap();
    let ctx = super::environment::context(P1, source);
    let test = |player: Value| json!({"pred":"DRAWN_THIS_TURN","player":player});
    assert!(holds(&w, &ctx, "HAND", test(me()), new));
    assert!(!holds(&w, &ctx, "HAND", test(foes()), new));
    assert!(!holds(&w, &ctx, "HAND", test(me()), old));
}

/// REQ-DSL-003. CR 302.6. Permanents controlled since your last turn began, also in another turn.
#[test]
fn req_dsl_003_controlled_since_your_turn_began() {
    let (mut w, source) = main_phase();
    let old = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    w.execute_one(GameEvent::TurnBegins { player: P1 }).unwrap();
    w.execute_one(GameEvent::TurnBegins { player: P2 }).unwrap();
    let held = put(&mut w, P2, ZoneKind::Hand, "Creature");
    let new = w
        .move_card(
            held,
            ZoneKind::Battlefield,
            Some(P2),
            ZoneChangeCause::Other,
        )
        .unwrap();
    let ctx = super::environment::context(P1, source);
    let test = json!({"pred":"CONTROLLED_SINCE_YOUR_TURN_BEGAN"});
    assert!(holds(&w, &ctx, "BATTLEFIELD", test.clone(), old));
    assert!(!holds(&w, &ctx, "BATTLEFIELD", test, new));
}

/// REQ-DSL-003. CR 119, 903.8. Life as the turn began, and casts of leaders, of any player.
#[test]
fn req_dsl_003_life_at_turn_start_and_leader_casts() {
    let of = |attr: &str| json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":attr}});
    let (mut w, source) = main_phase();
    let ability = at_end(json!([
        gain(of("LIFE_AT_TURN_START")),
        gain(of("COMMAND_CASTS"))
    ]));
    assert!(!refused("Artifact", ability.clone()));
    set(&mut w, source, ability);
    w.game.player_mut(P1).unwrap().set_life(13);
    assert_eq!(value(&w, source, of("LIFE_AT_TURN_START")), 20);
    w.begin_turn(P2).unwrap();
    w.game.player_mut(P1).unwrap().set_life(5);
    assert_eq!(value(&w, source, of("LIFE_AT_TURN_START")), 13);
    assert_eq!(value(&w, source, of("COMMAND_CASTS")), 0);
}

/// REQ-DSL-003. CR 608.2i. Permanents turned face up this turn and spells with a name this game.
#[test]
fn req_dsl_003_counts_of_names_and_faces() {
    let (mut w, source) = main_phase();
    let spell = put(&mut w, P1, ZoneKind::Stack, "Sorcery");
    face(&mut w, spell).name = "test.spell".into();
    let read = |key: &str| json!({"MEMORY":key});
    let [named, other, up] = [
        "controller.spellsCastThisGame.test.spell",
        "controller.spellsCastThisGame.test.other",
        "controller.turnedFaceUpThisTurn",
    ]
    .map(read);
    let ability = at_end(json!([&named, &other, &up].map(|v| gain(v.clone()))));
    assert!(!refused("Artifact", ability.clone()));
    set(&mut w, source, ability);
    let cast = TriggerEvent::new(vec![EventKind::Cast]);
    let turned = TriggerEvent::new(vec![EventKind::TurnedFaceUp]);
    w.count_deeds(&[
        cast.with_object(Some(spell), Some(spell)).with_player(P1),
        turned.with_object(Some(source), Some(source)),
    ]);
    let all = [named, other, up].map(|v| value(&w, source, v));
    assert_eq!(all, [1, 0, 1]);
}

/// REQ-LAYER-001. CR 611.3a. A static ability that holds once a player has visited a venue.
#[test]
fn req_layer_001_static_ability_after_a_visit() {
    let (mut w, source) = main_phase();
    let mut ability = sized(myself());
    ability[0]["condition"] = json!({"pred":"COMPARE","cmp":"GE",
        "lhs":{"MEMORY":"controller.venuesVisitedThisTurn"},"rhs":exactly(1)});
    assert!(!refused("Creature", ability.clone()));
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(&mut w, bear, ability);
    let power = |w: &World| InterpEnv::object(w, bear).unwrap().power;
    assert_eq!(power(&w), Some(2));
    w.play.chronicle.venues.insert(P1, 1);
    live(&mut w);
    assert_eq!(power(&w), Some(3));
    let _ = source;
}

/// REQ-SUB-003. CR 702.179. Speed is reduced, but never below 1.
#[test]
fn req_sub_003_speed_is_reduced() {
    use crate::designations::DesignationHost;
    let (mut w, source) = main_phase();
    let slower = json!({"op":"INCREASE_SPEED","player":me(),"amount":{"LITERAL":-2}});
    assert!(!refused("Artifact", at_end(json!([slower]))));
    run(&mut w, source, slower.clone());
    assert_eq!(w.speed(P1), None);
    for (from, to) in [(4, 2), (2, 1), (1, 1)] {
        w.set_speed(P1, Some(from));
        run(&mut w, source, slower.clone());
        assert_eq!(w.speed(P1), Some(to));
    }
}

/// REQ-EVENT-001. CR 614.1a, 107.1a. Mills are multiplied, and counters halved, rounded down.
#[test]
fn req_event_001_mills_multiplied_and_counters_halved() {
    let (mut w, source) = main_phase();
    for _ in 0..6 {
        put(&mut w, P2, ZoneKind::Library, "Sorcery");
    }
    let twice = replacing("MILLED", foes(), json!({"multiply":2}));
    assert!(!refused("Enchantment", twice.clone()));
    set(&mut w, source, twice);
    let before = w.zones.contents(ZoneId::Graveyard(P2)).len();
    let mill = json!({"op":"MILL","player":foes(),"count":exactly(3)});
    run(&mut w, source, mill);
    assert_eq!(w.zones.contents(ZoneId::Graveyard(P2)).len(), before + 6);
    let halved = replacing("COUNTERS_PUT", mine(), json!({"divide":2}));
    assert!(!refused("Enchantment", halved.clone()));
    set(&mut w, source, halved);
    let put_on = json!({"op":"PUT_COUNTERS","objects":myself(),"kind":"charge",
        "count":exactly(5)});
    run(&mut w, source, put_on);
    let kept = json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}});
    assert_eq!(value(&w, source, kept), 2);
}

/// REQ-DSL-010. CR 701.58a, 120.8. Another player cloaks, and the players who were dealt damage.
#[test]
fn req_dsl_010_cloaking_player_and_damaged_players() {
    let (mut w, source) = main_phase();
    let top = put(&mut w, P2, ZoneKind::Library, "Creature");
    let card = w.zones.object(top).unwrap().card;
    let cloak = json!({"op":"CLOAK","objects":it(),"player":foes()});
    round_trip(&cloak);
    run_as(&mut w, &named(top)(source), cloak);
    let id = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.live_controller(id), Some(P2));
    let follow = json!({"op":"FOLLOW_DAMAGE","bind":"$hit","players":true,"body":[
        {"op":"DEAL_DAMAGE","source":myself(),"recipients":foes(),"amount":exactly(2)},
        {"op":"LOSE_LIFE","player":{"ref":"BOUND","var":"$hit"},"amount":exactly(1)}]});
    round_trip(&follow);
    assert!(!refused("Artifact", at_end(json!([follow]))));
    run(&mut w, source, follow);
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 17));
}

/// REQ-DSL-010. CR 608.2h. A number is kept for each player.
#[test]
fn req_dsl_010_numbers_kept_for_each_player() {
    let (mut w, source) = main_phase();
    w.game.player_mut(P2).unwrap().set_life(7);
    let who = json!({"ref":"BOUND","var":"$p"});
    let each = |body: Value| json!({"op":"FOR_EACH","iterator":everyone(),"bind":"$p","body":body});
    let note = each(
        json!([{"op":"REMEMBER","key":"test.life.$p","into":"MEMORY",
        "value":{"PLAYER_ATTR":{"ref":"BOUND","var":"$p","attr":"LIFE"}}}]),
    );
    let back = each(json!([{"op":"GAIN_LIFE","player":who,"amount":{"MEMORY":"test.life.$p"}}]));
    round_trip(&note);
    assert!(!refused("Artifact", at_end(json!([note, back]))));
    run(&mut w, source, back.clone());
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 7), "nothing is kept yet");
    run(&mut w, source, note);
    run(&mut w, source, back);
    assert_eq!((life(&w, P1), life(&w, P2)), (40, 14));
}

/// REQ-EVENT-002. CR 603.2d. Abilities trigger again only for the events of some players.
#[test]
fn req_event_002_additional_triggers_for_the_events_of_players() {
    let extra = |kinds: Value| {
        json!({"type":"RULE","kind":"TRIGGER_RULE","action":"ADDITIONAL","kinds":kinds,
            "objects":mine(),"eventPlayers":foes()})
    };
    assert!(!refused("Enchantment", rule(extra(json!(["LIFE_LOST"])))));
    assert!(refused("Enchantment", rule(extra(json!(["ENTERS"])))));
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let lost = json!({"kind":"LIFE_LOST","subject":everyone()});
    set(&mut w, source, watcher(lost, json!([gain(exactly(1))])));
    set(&mut w, other, rule(extra(json!(["LIFE_LOST"]))));
    for (player, expected) in [(me(), 1), (foes(), 2)] {
        let lose = json!({"op":"LOSE_LIFE","player":player,"amount":exactly(1)});
        assert_eq!(hears(&w, |w| run(w, source, lose)), expected);
    }
}

/// REQ-EVENT-002. CR 603.2, 701.24a. Whose effect exiled a card or made a player shuffle.
#[test]
fn req_event_002_whose_effect_exiles_and_shuffles() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    let exiled = json!({"kind":"EXILED","subject":{"pred":"IS_CREATURE"},
        "filters":{"byPlayer":{"pred":"SAME_AS","ref":"CONTROLLER"}}});
    let exiled = watcher(exiled, json!([gain(exactly(1))]));
    assert!(!refused("Enchantment", exiled.clone()));
    set(&mut w, source, exiled);
    let exile = json!({"op":"MOVE","objects":it(),"toZone":"EXILE"});
    for (player, expected) in [(P1, 1), (P2, 0)] {
        let mut ctx = named(card)(source);
        ctx.controller = player;
        // What resolves is known to the host.
        let heard = hears(&w, |w| {
            w.play.hooks.current = Some(ctx.clone());
            run_as(w, &ctx, exile.clone());
        });
        assert_eq!(heard, expected);
    }
    let shuffled = |own: Value| {
        let event = json!({"kind":"SHUFFLED","subject":everyone(),"filters":{"ownEffect":own}});
        watcher(event, json!([gain(exactly(1))]))
    };
    assert!(!refused("Enchantment", shuffled(json!(false))));
    assert!(refused("Enchantment", shuffled(json!("NO"))));
    set(&mut w, source, shuffled(json!(false)));
    for (player, expected) in [(P1, 0), (P2, 1)] {
        let mut ctx = super::environment::context(P1, source);
        ctx.controller = player;
        let heard = hears(&w, |w| {
            w.play.hooks.current = Some(ctx);
            w.library_shuffled(P1).unwrap();
        });
        assert_eq!(heard, expected);
    }
}

/// REQ-EVENT-002. CR 702.24a, 702.72c. A card championed with a creature, and an unpaid upkeep.
#[test]
fn req_event_002_championed_cards_and_unpaid_upkeep() {
    let championed = json!({"kind":"EXILED","subject":{"pred":"IS_CREATURE"},
        "filters":{"championedWith":{"pred":"SAME_AS","ref":"SELF"}}});
    let unpaid = json!({"kind":"SACRIFICED","subject":myself(),"filters":{"unpaidUpkeep":true}});
    for (event, wrong, var) in [
        (championed, "SACRIFICED", "$champion"),
        (unpaid, "EXILED", "$cumulative"),
    ] {
        let ability = watcher(event.clone(), json!([gain(exactly(1))]));
        assert!(!refused("Creature", ability.clone()), "{event}");
        let mut other = event.clone();
        other["kind"] = json!(wrong);
        let other = watcher(other, json!([gain(exactly(1))]));
        assert!(refused("Creature", other), "{wrong}");
        let (mut w, source) = main_phase();
        let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        set(&mut w, source, ability);
        let champion = var == "$champion";
        for (known, expected) in [(false, 0), (true, 1)] {
            let mut ctx = super::environment::context(P1, source);
            if known {
                let own = vec![Referent::Object(source)];
                ctx.bindings.insert(var.into(), own);
            }
            let heard = hears(&w, |w| {
                w.play.hooks.current = Some(ctx);
                let (id, to, cause) = if champion {
                    (bear, ZoneKind::Exile, ZoneChangeCause::Other)
                } else {
                    (source, ZoneKind::Graveyard, ZoneChangeCause::Sacrifice)
                };
                w.move_card(id, to, None, cause).unwrap();
            });
            assert_eq!(heard, expected, "{var}");
        }
    }
}

/// REQ-ING-008. Shapes that can't be read or never be carried out are refused.
#[test]
fn req_ing_008_malformed_shapes() {
    let destroy = |mut test: Value| {
        test["zones"] = json!(["BATTLEFIELD"]);
        json!({"op":"DESTROY","objects":test})
    };
    for test in [
        json!({"pred":"PROTECTED_BY"}),
        json!({"pred":"CONTROLLER_MATCHES","matches":"RICH"}),
        json!({"pred":"HAS_MOST"}),
        json!({"pred":"ENCHANTS","value":7}),
        json!({"pred":"BANDED_WITH"}),
        json!({"pred":"EXPLOITED_BY","ref":"CONTROLLER"}),
        json!({"pred":"DRAWN_THIS_TURN","player":3}),
        json!({"pred":"CONTROLLED_SINCE_YOUR_TURN_BEGAN","player":me()}),
    ] {
        unreadable(destroy(test));
    }
    unreadable(json!({"op":"CLOAK","objects":it(),"player":1}));
    unreadable(
        json!({"op":"FOLLOW_DAMAGE","bind":"$hit","players":false,"body":[
        {"op":"DEAL_DAMAGE","source":myself(),"recipients":foes(),"amount":exactly(2)}]}),
    );
    for bad in [
        replacing("MILLED", me(), json!({"multiply":1})),
        replacing("MILLED", me(), json!({"divide":2})),
        replacing("COUNTERS_PUT", mine(), json!({"divide":1})),
        replacing("COUNTERS_PUT", mine(), json!({"divide":2,"add":1})),
    ] {
        assert!(refused("Enchantment", bad.clone()), "{bad}");
    }
}
