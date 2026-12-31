// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Combat restrictions about company and direction, activation windows before combat, extra
//! combats, more events, phasing until the source leaves, votes and prizes (REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::combat::{AttackHost, AttackState};
use crate::interp::{EvalContext, InterpEnv, Referent, eval_value};
use crate::permanent::AttackTarget;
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

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

/// A triggered ability on `event` that gains 1 life.
fn watcher(event: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT","event":event},
        "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}])
}

/// How often the abilities trigger in what `f` does.
fn hears(w: &mut World, f: impl FnOnce(&mut World)) -> usize {
    let before = w.play.waiting.len();
    f(w);
    w.play.waiting.len() - before
}

fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    eval_value(w, &super::environment::context(P1, source), &v).unwrap()
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn lits(n: i64) -> Value {
    json!({"LITERAL":n})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn bound(w: &mut World, source: ObjectId, id: ObjectId, step: Value) {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(id)]);
    run_as(w, &ctx, step);
}

fn attack(w: &mut World, id: ObjectId) {
    w.begin_phase(Phase::Combat).unwrap();
    AttackState::set_attacking(w, id, AttackTarget::Player(P2));
}

/// REQ-CORE-006, REQ-ING-008. CR 506.5, 508.1c, 509.1b. The company that a creature needs.
#[test]
fn req_core_006_restrictions_about_company_are_checked_at_load() {
    let with = |kind: &str, extra: Value| {
        let mut r = json!({"type":"RULE","kind":kind,"players":{"players":"ALL_PLAYERS"}});
        let who = if kind == "ATTACK_RESTRICTION" {
            "attackers"
        } else {
            "blockers"
        };
        r[who] = itself();
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        rule(r)
    };
    let power = json!({"pred":"POWER","cmp":"GT","value":{"ATTR":{"ref":"SELF","attr":"POWER"}}});
    for kind in ["ATTACK_RESTRICTION", "BLOCK_RESTRICTION"] {
        for good in [
            json!({"onlyAlone":true}),
            json!({"notAlone":true,"minOthers":2}),
            json!({"alongside":power}),
        ] {
            assert!(!refused("Creature", with(kind, good.clone())), "{good}");
        }
        for bad in [
            json!({"onlyAlone":false}),
            json!({"minOthers":2}),
            json!({"notAlone":true,"minOthers":0}),
            json!({"onlyAlone":true,"notAlone":true}),
            json!({"alongside":7}),
        ] {
            assert!(refused("Creature", with(kind, bad.clone())), "{bad}");
        }
    }
    let near = json!({"onlyNearestOpponent":"chosenDirection"});
    assert!(!refused(
        "Creature",
        with("ATTACK_RESTRICTION", near.clone())
    ));
    assert!(refused("Creature", with("BLOCK_RESTRICTION", near)));
}

/// REQ-CORE-006. CR 508.1c. Only the nearest opponent in the stored direction can be attacked.
#[test]
fn req_core_006_attack_only_the_nearest_opponent() {
    let (mut w, source) = main_phase();
    let p3 = w.game.add_player(20).unwrap();
    set(
        &mut w,
        source,
        rule(json!({"type":"RULE","kind":"ATTACK_RESTRICTION",
            "attackers":creatures(),
            "onlyNearestOpponent":"chosenDirection","players":{"players":"ALL_PLAYERS"}})),
    );
    let step = |word: &str| {
        json!({"op":"NATIVE_EFFECT","id":"native.choice.store","version":1,"params":{
            "store":"chosenDirection","choice":{"chooser":me(),"kind":"MODE",
                "candidates":{"ENUM":[word]}}}})
    };
    let banned = |w: &World| {
        let rules = w.live_rules().unwrap();
        let entry = rules.entries(RuleKind::AttackRestriction)[0].clone();
        [P2, p3].map(|p| AttackHost::target_matches(w, &entry, source, AttackTarget::Player(p)))
    };
    assert_eq!(banned(&w), [false, false]);
    run(&mut w, source, step("LEFT"));
    assert_eq!(banned(&w), [false, true]);
    run(&mut w, source, step("RIGHT"));
    assert_eq!(banned(&w), [true, false]);
}

/// REQ-ACT-001. CR 506.8c. Windows that close with the first combat phase of the turn.
#[test]
fn req_act_001_activate_only_before_attackers() {
    let ability = |timing: &str| {
        json!([{"kind":"ACTIVATED","abilityId":"test.act","timing":timing,
            "cost":[{"cost":"PAY_MANA","mana":"{0}"}],
            "effect":[{"op":"GAIN_LIFE","player":me(),"amount":lits(1)}]}])
    };
    for timing in [
        "BEFORE_ATTACKERS",
        "OPPONENT_BEFORE_ATTACKERS",
        "OPPONENT_BEFORE_COMBAT",
        "BEFORE_BLOCKERS",
        "BEFORE_END_OF_COMBAT",
    ] {
        assert!(!refused("Creature", ability(timing)), "{timing}");
    }
    assert!(refused("Creature", ability("BEFORE_LUNCH")));
}

/// REQ-EVENT-002. CR 701.14a, 701.59, 701.61. Fights, evidence and foraging are events.
#[test]
fn req_event_002_fought_evidence_and_foraged() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let fought = watcher(json!({"kind":"FOUGHT","subject":creatures()}));
    assert!(!refused("Creature", fought.clone()));
    set(&mut w, source, fought);
    let fight = json!({"op":"FIGHT","first":itself(),"second":{"ref":"BOUND","var":"$it"}});
    assert_eq!(hears(&mut w, |w| bound(w, source, other, fight)), 2);

    let (mut w, source) = main_phase();
    for _ in 0..3 {
        put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    }
    let foraged = watcher(json!({"kind":"FORAGED","subject":me()}));
    assert!(!refused("Creature", foraged.clone()));
    set(&mut w, source, foraged);
    let forage = fineprint_dsl::ability::KeywordInstanceAST::new(
        fineprint_dsl::ability::AbilityBase::new("test.forage"),
        "FORAGE",
    );
    let steps = crate::keywords::expand_action(&forage).unwrap();
    let ctx = super::environment::context(P1, source);
    let act = |w: &mut World| {
        let c = &mut ChoiceContext::auto_default();
        w.instruction(c, &ctx, &steps[0]).unwrap();
    };
    assert_eq!(hears(&mut w, act), 1);
    // Nothing is left to exile or sacrifice.
    assert_eq!(hears(&mut w, act), 0);
    let evidence = watcher(json!({"kind":"EVIDENCE_COLLECTED","subject":me()}));
    assert!(!refused("Creature", evidence));
    assert!(refused(
        "Creature",
        watcher(json!({"kind":"FORAGED","subject":itself()}))
    ));
}

/// REQ-EVENT-002. The filters for the current step and for both creatures of a block.
#[test]
fn req_event_002_step_and_subject_filters() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let untapped = |on: Value| {
        watcher(json!({"kind":"UNTAPPED","subject":itself(),"filters":{"duringUntapStep":on}}))
    };
    assert!(!refused("Creature", untapped(json!(true))));
    assert!(refused("Creature", untapped(json!("YES"))));
    let step = |name: &str| {
        watcher(json!({"kind":"TAPPED","subject":creatures(),"filters":{"duringStep":name}}))
    };
    assert!(!refused("Creature", step("DECLARE_ATTACKERS")));
    assert!(refused("Creature", step("LUNCH")));
    set(&mut w, source, step("DECLARE_ATTACKERS"));
    let tap = json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":itself()});
    assert_eq!(hears(&mut w, |w| run(w, source, tap)), 0);

    let smaller = json!({"kind":"BECOMES_BLOCKED","subject":creatures(),"filters":{"by":{
        "pred":"POWER","cmp":"LT",
        "value":{"ATTR":{"ref":"BOUND","var":"$eventSubject","attr":"POWER"}}}}});
    assert!(!refused("Creature", watcher(smaller.clone())));
    set(&mut w, source, watcher(smaller));
    let own = InterpEnv::object(&w, source).unwrap().power.unwrap();
    attack(&mut w, source);
    let heard = hears(&mut w, |w| w.put_blocking(&[other], source).unwrap());
    assert_eq!(heard, usize::from(2 < own));
}

/// REQ-EVENT-002. CR 603.10d. Who loses control of a permanent controls its ability about that.
#[test]
fn req_event_002_lost_control_belongs_to_the_former_controller() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        watcher(json!({"kind":"CONTROL_CHANGED","subject":itself()})),
    );
    let step = json!({"op":"GAIN_CONTROL","objects":itself(),"player":{"ref":"EACH_OPPONENT"},
        "duration":{"kind":"PERMANENT"}});
    assert_eq!(hears(&mut w, |w| run(w, source, step)), 1);
    assert_eq!(w.live_controller(source), Some(P2));
    assert_eq!(w.play.waiting.last().unwrap().0.controller, P1);
    assert!(refused(
        "Creature",
        watcher(json!({"kind":"TAPPED","subject":itself(),"filters":{"gained":true}}))
    ));
}

/// REQ-EVENT-002. CR 116.2h. Foretelling a card is a special action that is observed.
#[test]
fn req_event_002_special_actions_have_a_kind() {
    let (mut w, source) = main_phase();
    let foretold = watcher(json!({"kind":"SPECIAL_ACTION_TAKEN","subject":me(),
        "filters":{"kind":"FORETELL"}}));
    assert!(!refused("Creature", foretold.clone()));
    set(&mut w, source, foretold);
    for (kind, want) in [("FORETELL", 1), ("PLOT", 0)] {
        let act = |w: &mut World| w.special_action_taken(P1, source, source, kind).unwrap();
        assert_eq!(hears(&mut w, act), want);
    }
}

/// REQ-DSL-003. CR 608.2h, 702.122. A creature that crewed counts also after it has left.
#[test]
fn req_dsl_003_crew_that_has_left_counts() {
    let (mut w, source) = main_phase();
    let crew = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let amount = json!({"COUNT":{"pred":"CREWED_THIS_TURN","ref":"SELF"}});
    let mut abilities = watcher(json!({"kind":"ATTACKS","subject":itself()}));
    abilities[0]["effect"][0]["amount"] = amount.clone();
    set(&mut w, source, abilities);
    w.record_crew(source, &[crew]).unwrap();
    assert_eq!(value(&w, source, amount.clone()), 1);
    let gone = json!({"op":"DESTROY","objects":{"ref":"BOUND","var":"$it"}});
    bound(&mut w, source, crew, gone);
    assert!(w.permanents.get(crew).is_none());
    assert_eq!(value(&w, source, amount), 1);
}

/// REQ-DSL-010. CR 610.3, 702.26. Phased out until the source leaves the battlefield.
#[test]
fn req_dsl_010_phased_out_until_the_source_leaves() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let step = json!({"op":"PHASE_OUT","objects":{"ref":"BOUND","var":"$it"},
        "until":"SOURCE_LEAVES","tapOnPhaseIn":true});
    round_trip(&step);
    unreadable(json!({"op":"PHASE_OUT","objects":itself(),"until":"NEVER"}));
    unreadable(json!({"op":"PHASE_OUT","objects":itself(),"tapOnPhaseIn":true}));
    bound(&mut w, source, other, step);
    let out = |w: &World| w.permanents.get(other).unwrap().status().phased_out;
    assert!(out(&w));
    w.phasing_step(P2).unwrap();
    assert!(out(&w));
    run(&mut w, source, json!({"op":"DESTROY","objects":itself()}));
    assert!(!out(&w));
    assert!(w.permanents.get(other).unwrap().status().tapped);
}

/// REQ-DSL-010. CR 509.1h, 509.4. A creature starts to block, and one that leaves combat takes
/// its block with it.
#[test]
fn req_dsl_010_blocks_that_start_and_end() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let leave = json!({"op":"REMOVE_FROM_COMBAT","objects":{"ref":"BOUND","var":"$it"},
        "unblocks":true});
    round_trip(&leave);
    unreadable(json!({"op":"REMOVE_FROM_COMBAT","objects":itself(),"unblocks":false}));
    let mut abilities = watcher(json!({"kind":"ATTACKS","subject":itself()}));
    abilities[0]["effect"] = json!([{"op":"REMOVE_FROM_COMBAT","objects":itself(),
        "unblocks":true}]);
    set(&mut w, source, abilities);
    attack(&mut w, source);
    let block = json!({"op":"BECOME_BLOCKED","objects":itself(),
        "by":{"ref":"BOUND","var":"$it"}});
    round_trip(&block);
    bound(&mut w, source, other, block);
    assert!(w.permanents.blocked(source));
    bound(&mut w, source, other, leave);
    assert!(!w.permanents.blocked(source));
}

/// REQ-DSL-010. CR 701.38d. A player with an additional vote votes twice.
#[test]
fn req_dsl_010_additional_votes() {
    let (mut w, source) = main_phase();
    let extra = |optional: Value| {
        rule(
            json!({"type":"RULE","kind":"ZONE_RULE","action":"EXTRA_VOTE","players":me(),
            "optional":optional}),
        )
    };
    assert!(!refused("Creature", extra(json!(true))));
    assert!(refused("Creature", extra(json!("MAYBE"))));
    set(
        &mut w,
        source,
        rule(json!({"type":"RULE","kind":"ZONE_RULE","action":"EXTRA_VOTE","players":me()})),
    );
    let votes = |w: &World, p| crate::effects::FlowHost::extra_votes(w, p).unwrap();
    assert_eq!(votes(&w, P1), [(Some(source), false)]);
    assert!(votes(&w, P2).is_empty());
}

/// REQ-DSL-003. CR 500.9. The first step of its kind this turn.
#[test]
fn req_dsl_003_first_step_of_the_turn() {
    let (mut w, source) = main_phase();
    let first = json!({"MEMORY":"turn.firstEnd"});
    let mut abilities = watcher(json!({"kind":"ATTACKS","subject":itself()}));
    abilities[0]["effect"][0]["amount"] = first.clone();
    assert!(!refused("Creature", abilities.clone()));
    set(&mut w, source, abilities);
    assert_eq!(value(&w, source, first.clone()), 0);
    w.begin_phase(Phase::Ending).unwrap();
    for want in [1, 0] {
        w.begin_step(Step::End).unwrap();
        assert_eq!(value(&w, source, first.clone()), want);
    }
    assert_eq!(
        value(&w, source, json!({"MEMORY":"controller.ringTempts"})),
        0
    );
}

/// REQ-DSL-015. CR 508.1c. An extra combat in which only some creatures can attack.
#[test]
fn req_dsl_015_extra_combat_for_some_attackers() {
    let ability = |only: Value| {
        let mut a = watcher(json!({"kind":"ATTACKS","subject":itself()}));
        a[0]["effect"] = json!([{"op":"NATIVE_EFFECT","id":"native.turn.extra_phase","version":1,
            "params":{"after":"THIS_COMBAT","phase":"Combat","onlyAttackers":only}}]);
        a
    };
    assert!(!refused("Creature", ability(itself())));
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        rule(
            json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":creatures(),
            "exceptAttackers":itself(),"players":{"players":"ALL_PLAYERS"}}),
        ),
    );
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let rules = w.live_rules().unwrap();
    let entry = &rules.entries(RuleKind::AttackRestriction)[0];
    assert!(!AttackHost::attacker_matches(&w, entry, source));
    assert!(AttackHost::attacker_matches(&w, entry, other));
}
