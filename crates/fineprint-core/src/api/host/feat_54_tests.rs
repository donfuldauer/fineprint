// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Choices of several players at once, biddings, devotion, declared and divided combat, and control
//! during one combat phase (REQ-DSL-010, REQ-DSL-015, REQ-TURN-002). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{
    ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, ChoiceValue as Answer, Status,
};
use crate::interp::{EvalContext, InterpEnv, Referent};
use crate::memory::ChoiceValue as Stored;
use crate::permanent::{AttackState, AttackTarget};
use fineprint_dsl::ability::RuleKind;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

/// Why a card of this type with `abilities` is refused, when it is read, registered or tried out.
fn fault(card_type: &str, abilities: Value) -> Option<String> {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = abilities;
    let mut def = match serde_json::from_value::<CardDefinitionDSL>(def) {
        Ok(def) => def,
        Err(e) => return Some(e.to_string()),
    };
    if card_type != "Creature" {
        let f = &mut def.faces[0];
        f.card_types = vec![card_type.into()];
        f.subtypes = vec![];
        (f.power, f.toughness) = (None, None);
    }
    let def = match def.seal() {
        Ok(def) => def,
        Err(e) => return Some(format!("{e:?}")),
    };
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    if !report.rejected.is_empty() {
        return Some(format!("{:?}", report.rejected));
    }
    let faults = engine.get_card_support_report().remove(0).faults;
    (!faults.is_empty()).then(|| format!("{faults:?}"))
}

/// Whether a card of this type with `abilities` is refused.
fn refused(card_type: &str, abilities: Value) -> bool {
    fault(card_type, abilities).is_some()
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

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn value(w: &World, source: ObjectId, raw: Value) -> i64 {
    let ast: ValueExpressionAST = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ast).unwrap(), raw);
    let ctx = super::environment::context(P1, source);
    crate::interp::eval_value(w, &ctx, &ast).unwrap()
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// A card with a triggered ability that carries out `effect`.
fn at_entry(effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.enters",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[effect]}])
}

fn activated(effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"TAP_SOURCE"}],"effect":effect}])
}

fn number(n: i64) -> ChoiceResponse {
    ChoiceResponse::SubmitChoiceValue {
        value: Answer::Number(n),
    }
}

fn poison(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().counter("poison")
}

fn attack(w: &mut World, id: ObjectId) {
    let attack = AttackState::Attacking(Some(AttackTarget::Player(P2)));
    w.permanents.set_attack(id, attack).unwrap();
}

/// REQ-DSL-010. CR 101.4, 608.2d. Every player chooses a number in secret, then all are known.
#[test]
fn req_dsl_010_each_player_chooses_a_number_in_secret() {
    let pick = |store: &str| {
        native(
            "native.choice.each",
            json!({"players":everyone(),"store":store,
                "choice":{"chooser":me(),"kind":"NUMBER","min":{"LITERAL":0}}}),
        )
    };
    let lose = json!({"op":"FOR_EACH","iterator":everyone(),"bind":"$p","body":[
        {"op":"LOSE_LIFE","player":{"ref":"BOUND","var":"$p"},"amount":{"MEMORY":"n.$p"}}]});
    assert!(!refused("Enchantment", at_entry(pick("n"))));
    assert!(refused("Enchantment", at_entry(pick("n.x"))));
    let (w, source) = main_phase();
    let step = pick("n");
    let mut w = answered(
        &w,
        move |w, c| {
            w.instruction(
                c,
                &super::environment::context(P1, source),
                &op(step.clone()),
            )
        },
        |q| {
            assert!(q.hidden);
            Some(number(if q.chooser == P1 { 3 } else { 5 }))
        },
    );
    assert_eq!(value(&w, source, json!({"MEMORY":"n.max"})), 5);
    assert_eq!(value(&w, source, json!({"MEMORY":"n.min"})), 3);
    let kept = |w: &World, key: &str| w.memories.get(source).unwrap().choice(key).cloned();
    let of = |p: PlayerId| format!("n.player.{}", p.get());
    assert_eq!(kept(&w, &of(P1)), Some(Stored::Number(3)));
    assert_eq!(kept(&w, &of(P2)), Some(Stored::Number(5)));
    run(&mut w, source, lose);
    assert_eq!([life(&w, P1), life(&w, P2)], [17, 15]);
}

/// REQ-DSL-010. CR 101.4, 608.2d. A word chosen in secret is kept as its place in the list.
#[test]
fn req_dsl_010_each_player_chooses_a_word_in_secret() {
    let step = native(
        "native.choice.each",
        json!({"players":{"ref":"EACH_OPPONENT"},"store":"w",
            "choice":{"chooser":me(),"kind":"MODE","candidates":{"ENUM":["hush","speak"]}}}),
    );
    assert!(!refused("Enchantment", at_entry(step.clone())));
    let (w, source) = main_phase();
    let w = answered(
        &w,
        move |w, c| {
            w.instruction(
                c,
                &super::environment::context(P1, source),
                &op(step.clone()),
            )
        },
        |_| Some(ChoiceResponse::SelectModes { modes: vec![1] }),
    );
    assert_eq!(value(&w, source, json!({"MEMORY":"w.count.speak"})), 1);
    assert_eq!(value(&w, source, json!({"MEMORY":"w.count.hush"})), 0);
    let kept = w.memories.get(source).unwrap();
    let key = format!("w.player.{}", P2.get());
    assert_eq!(kept.choice(&key), Some(&Stored::Number(2)));
}

/// REQ-DSL-010. CR 608.2d. The bidding goes round until the high bid stands.
#[test]
fn req_dsl_010_a_bidding_for_life() {
    let step = native("native.choice.bid", json!({"store":"bid"}));
    assert!(!refused("Enchantment", at_entry(step.clone())));
    let wrong = native("native.choice.bid", json!({"store":"bid","most":3}));
    assert!(refused("Enchantment", at_entry(wrong)));
    let (w, source) = main_phase();
    let mut bids = vec![
        ChoiceResponse::Yes,
        number(2),
        ChoiceResponse::Yes,
        number(4),
        ChoiceResponse::No,
    ]
    .into_iter();
    let mut w = answered(
        &w,
        move |w, c| {
            w.instruction(
                c,
                &super::environment::context(P1, source),
                &op(step.clone()),
            )
        },
        move |_| bids.next(),
    );
    assert_eq!(w.kept_player(source, "chosenPlayer"), Some(P1));
    let lose = json!({"op":"LOSE_LIFE","player":{"ref":"REMEMBERED","key":"chosenPlayer"},
        "amount":{"MEMORY":"bid"}});
    run(&mut w, source, lose);
    assert_eq!([life(&w, P1), life(&w, P2)], [16, 20]);
}

/// REQ-DSL-003. CR 700.5. A static ability raises every devotion of its controller.
#[test]
fn req_dsl_003_devotion_raised_by_a_rule() {
    let law = |amount: i64| {
        rule(
            json!({"type":"RULE","kind":"ZONE_RULE","action":"DEVOTION_PLUS","players":me(),
            "amount":amount}),
        )
    };
    assert!(!refused("Enchantment", law(1)));
    assert!(refused("Enchantment", law(0)));
    let (mut w, source) = main_phase();
    let white = ["white".to_owned()];
    let before = InterpEnv::devotion(&w, P1, &white);
    set(&mut w, source, law(1));
    assert_eq!(InterpEnv::devotion(&w, P1, &white), before + 1);
    let both = ["white".to_owned(), "black".to_owned()];
    let other = InterpEnv::devotion(&w, P2, &both);
    put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    assert_eq!(InterpEnv::devotion(&w, P2, &both), other);
}

/// REQ-EVENT-001. CR 614.1a, 614.6. One counter instead, and no more of them this turn.
#[test]
fn req_event_001_one_poison_counter_and_no_more() {
    let ability = |amount: i64| {
        json!([{"kind":"REPLACEMENT","abilityId":"test.dose",
            "match":{"event":"COUNTERS_PUT","affected":me(),"filters":{"kind":"poison"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"amount":amount}},
                {"op":"INSTEAD","instructions":[{"op":"CREATE_CONTINUOUS_EFFECT",
                    "duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"RULE","kind":"PROHIBITION","action":"PUT_COUNTERS",
                        "counterKind":"poison","players":me()}]}]}]}])
    };
    assert!(!refused("Enchantment", ability(1)));
    assert!(refused("Enchantment", ability(-1)));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability(1));
    let dose = json!({"op":"PUT_COUNTERS","objects":me(),"kind":"poison","count":{"LITERAL":3}});
    run(&mut w, source, dose.clone());
    assert_eq!(poison(&w, P1), 1);
    run(&mut w, source, dose);
    assert_eq!(poison(&w, P1), 1);
}

/// REQ-TURN-001. CR 500.8. Instructions carried out as the added phase begins.
#[test]
fn req_turn_001_instructions_at_the_beginning_of_an_added_phase() {
    let more = |begin: Value| {
        native(
            "native.turn.extra_phase",
            json!({"after":"THIS_MAIN","phase":"Combat","atBeginning":begin}),
        )
    };
    let untap = json!([{"op":"TAP_OR_UNTAP","action":"UNTAP","objects":creatures()}]);
    assert!(!refused("Creature", at_entry(more(untap))));
    for wrong in [
        json!([]),
        json!([native("native.turn.end_turn", json!({}))]),
    ] {
        assert!(refused("Creature", at_entry(more(wrong))));
    }
}

/// REQ-DSL-004. CR 500.1. A ban by the number of turns that the affected player has begun.
#[test]
fn req_dsl_004_turns_begun_by_the_affected_player() {
    let ban = rule(json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
        "players":{"ref":"EACH_OPPONENT"},"objects":{"zones":["STACK"],
        "pred":"MANA_VALUE","cmp":"GT","value":{"MEMORY":"affected.turnsTaken"}}}));
    assert!(!refused("Artifact", ban.clone()));
    let (mut w, source) = main_phase();
    w.play.turns.insert(P2, 2);
    set(&mut w, source, ban);
    let mut rules = w.play.rules.applying(RuleKind::Prohibition, P2);
    let entry = rules.next().unwrap();
    assert_eq!(
        entry.modification.params["objects"]["value"],
        json!({"LITERAL":2})
    );
}

/// REQ-TURN-002. CR 508.1c, 608.2i. A player who did nothing on their last turn can't be attacked.
#[test]
fn req_turn_002_attacks_by_the_last_turn_of_the_defender() {
    let none = |key: &str| {
        json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":format!("affected.{key}LastOwnTurn")},
            "rhs":{"LITERAL":0}})
    };
    let law = rule(
        json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":creatures(),
        "attackTarget":{"defendingPlayer":{"op":"AND","conditions":[
            none("spellsCast"), none("nontokensEntered")]}}}),
    );
    assert!(!refused("Enchantment", law.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, law);
    w.begin_turn(P2).unwrap();
    let entered = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let view = InterpEnv::object(&w, entered).unwrap();
    w.play.entered.push(view);
    w.begin_turn(P1).unwrap();
    let fact = |w: &World, p| w.condition_fact(p, "controller.nontokensEnteredLastOwnTurn");
    assert_eq!([fact(&w, P1), fact(&w, P2)], [Some(0), Some(1)]);
    let rules = w.live_rules().unwrap();
    let entry = &rules.entries(RuleKind::AttackRestriction)[0];
    let judged = |p| {
        let raw = &entry.modification.params["attackTarget"]["defendingPlayer"];
        let mut ctx = super::environment::context(P1, source);
        ctx.that_player = Some(p);
        let test = serde_json::from_value(raw.clone()).unwrap();
        crate::interp::eval_predicate_player(&w, &ctx, &test, p).unwrap()
    };
    assert!(judged(P1) && !judged(P2));
}

/// REQ-CORE-004. CR 701.20a. The first card drawn each turn is revealed, and a trigger knows it.
#[test]
fn req_core_004_the_first_drawn_card_is_revealed() {
    let law = json!({"type":"RULE","kind":"ZONE_RULE","action":"REVEAL_FIRST_DRAW","players":me()});
    let trigger = json!({"kind":"TRIGGERED","abilityId":"test.shown","trigger":{"mode":"EVENT",
        "event":{"kind":"DRAWN","subject":me(),"filters":{"revealed":true}}},
        "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]});
    let both = json!([rule(law)[0], trigger]);
    assert!(!refused("Enchantment", both.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, both);
    let old = w.zones.contents(ZoneId::Hand(P1));
    let draw = json!({"op":"DRAW","player":everyone(),"count":{"LITERAL":2}});
    run(&mut w, source, draw);
    let hand = w.zones.contents(ZoneId::Hand(P1));
    let shown = hand
        .iter()
        .filter(|id| !old.contains(id))
        .filter(|id| w.play.knowledge.can_identify(&w.zones, P2, **id) == Ok(true));
    assert_eq!(shown.count(), 1);
    assert_eq!(w.play.waiting.len(), 1);
}

/// REQ-CAST-001. CR 508.6, 605.1a. Mana of one color for each opponent attacked this turn.
#[test]
fn req_cast_001_mana_for_each_attacked_opponent() {
    let modes: Vec<Value> = ["W", "U", "B", "R", "G"]
        .iter()
        .map(|c| {
            json!({"id":c,"effect":[{"op":"REPEAT","times":{"MEMORY":"controller.attackedOpponents"},
                "body":[native("native.mana.add", json!({"chosenColor":c}))]}]})
        })
        .collect();
    let mut ability = activated(json!([{"op":"CHOOSE_MODE","chooser":me(),"modes":modes,
        "min":1,"max":1}]));
    ability[0]["isManaAbility"] = json!(true);
    assert!(!refused("Artifact", ability));
}

/// REQ-DSL-003. CR 506.2. Whether a player is the defending player, also without an attack.
#[test]
fn req_dsl_003_the_defending_player() {
    let (mut w, source) = main_phase();
    let test =
        serde_json::from_value(json!({"pred":"HAS_DESIGNATION","kind":"defending"})).unwrap();
    let ctx = super::environment::context(P1, source);
    let holds = |w: &World, p| crate::interp::eval_predicate_player(w, &ctx, &test, p) == Ok(true);
    assert!(!holds(&w, P2));
    w.begin_phase(Phase::Combat).unwrap();
    assert!(holds(&w, P2) && !holds(&w, P1));
    attack(&mut w, source);
    assert!(holds(&w, P2) && !holds(&w, P1));
}

/// REQ-LAYER-001. CR 613.1f. Activated abilities of a chosen creature for this turn.
#[test]
fn req_layer_001_abilities_gained_from_a_target() {
    let gain = json!([{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
            "modification":{"op":"GAIN_ACTIVATIONS","cards":{"ref":"TARGET","slot":0}}}]}]);
    let mut ability = activated(gain.clone());
    ability[0]["targets"] = json!([{"slot":0,"min":1,"max":1,"selector":creatures()}]);
    assert_eq!(fault("Creature", ability), None);
    let (mut w, source) = main_phase();
    let donor = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let given = json!([{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]);
    set(&mut w, donor, activated(given));
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(donor)]);
    let mut step = gain[0].clone();
    step["effects"][0]["modification"]["cards"] = json!({"ref":"BOUND","var":"$it"});
    run_as(&mut w, &ctx, step);
    let has = |w: &World| {
        let card = w.combat_object(source).unwrap();
        let abilities = card.characteristics.abilities.iter();
        abilities
            .filter(|a| a.base().ability_id.ends_with("test.act"))
            .count()
    };
    assert_eq!(has(&w), 1);
    set(&mut w, donor, json!([]));
    assert_eq!(has(&w), 1);
}

/// REQ-LAYER-001. CR 201.4, 607.2d. The name of a permanent is the last chosen name.
#[test]
fn req_layer_001_name_that_was_chosen() {
    let named = json!([{"kind":"STATIC","abilityId":"test.name","effects":[{"type":"CHAR",
        "layer":"3","affected":{"ref":"SELF"},
        "modification":{"op":"SET_NAME","chosenName":true}}]}]);
    assert!(!refused("Creature", named.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, named);
    let names = |w: &World| InterpEnv::object(w, source).unwrap().characteristics.names;
    let old = names(&w);
    w.memories
        .get_mut_or_default(source)
        .set_choice("chosenName", Stored::CardName("Test Alias".into()));
    live(&mut w);
    assert_ne!(names(&w), old);
    assert!(names(&w).contains("Test Alias"));
}

/// REQ-EVENT-002. CR 122.1, 603.2. The kind and number of the counters of the event.
#[test]
fn req_event_002_the_same_counters() {
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.same","trigger":{"mode":"EVENT",
        "event":{"kind":"COUNTERS_PUT","subject":creatures(),
            "bind":{"kind":"$kind","amount":"$eventAmount"}}},
        "effect":[{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":{"chosen":"$kind"},
            "count":{"MEMORY":"event.amount"}}]}]);
    assert!(!refused("Creature", ability));
    let mut ctx = EvalContext::new(P1);
    let word = fineprint_dsl::ability::FilterValue::Name("slime".into());
    let fields = [("$kind".to_owned(), crate::triggers::EventField::Value(word))].into();
    super::triggers::bind_fields(&mut ctx, &fields);
    assert!(ctx.chosen.contains_key("$kind"));
}

/// REQ-TURN-002. CR 510.1c. An unblocked attacker divides its damage among the defenders.
#[test]
fn req_turn_002_damage_divided_among_the_defenders() {
    let law = rule(json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT",
        "assignment":"MAY_DIVIDE_AMONG_DEFENDERS","objects":{"ref":"SELF"}}));
    assert!(!refused("Creature", law.clone()));
    let (mut w, _) = main_phase();
    let attacker = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let victim = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    set(&mut w, attacker, law);
    w.begin_phase(Phase::Combat).unwrap();
    attack(&mut w, attacker);
    let w = answered(
        &w,
        |w, c| w.combat_step(Step::CombatDamage, P1, c),
        move |q| match &q.payload {
            ChoicePayload::DivideValue { recipients, .. } => {
                let share = |t: &ChoiceTarget| {
                    u64::from([ChoiceTarget::Player(P2), ChoiceTarget::Object(victim)].contains(t))
                };
                let assignments = recipients.iter().map(|(t, _)| (*t, share(t))).collect();
                Some(ChoiceResponse::SubmitDivision { assignments })
            }
            _ => Some(ChoiceResponse::Yes),
        },
    );
    assert_eq!(life(&w, P2), 19);
    assert_eq!(w.events.markers().damage(victim), 1);
}

/// REQ-TURN-002. CR 509.1. The attacking player chooses how creatures block.
#[test]
fn req_turn_002_the_attacking_player_declares_blocks() {
    let law = |kind: &str| {
        rule(json!({"type":"RULE","kind":kind,"players":everyone(),
            "declaredBy":{"ref":"ACTIVE_PLAYER"}}))
    };
    assert!(!refused("Enchantment", law("BLOCK_REQUIREMENT")));
    assert!(refused("Enchantment", law("ATTACK_REQUIREMENT")));
    let (mut w, _) = main_phase();
    let owned = put(&mut w, P2, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, owned, law("BLOCK_REQUIREMENT"));
    let rules = w.live_rules().unwrap();
    w.play.combat.prepare(rules, P2);
    assert_eq!(w.declaring_player(false), P1);
}

/// REQ-TURN-003. CR 724.1. Control of a player during their next combat phase only.
#[test]
fn req_turn_003_control_during_one_combat_phase() {
    let step = |phase: &str| {
        native(
            "native.turn.control_player",
            json!({"player":{"ref":"EACH_OPPONENT"},"phase":phase}),
        )
    };
    let (mut w, source) = main_phase();
    run(&mut w, source, step("Combat"));
    let by = |w: &World| w.play.control.controller_of(P2);
    w.begin_phase(Phase::Combat).unwrap();
    assert_eq!(by(&w), P2);
    w.begin_turn(P2).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    assert_eq!(by(&w), P2);
    w.begin_phase(Phase::Combat).unwrap();
    assert_eq!(by(&w), P1);
    w.begin_phase(Phase::PostcombatMain).unwrap();
    assert_eq!(by(&w), P2);
    w.begin_phase(Phase::Combat).unwrap();
    assert_eq!(by(&w), P2);
    assert!(refused("Creature", at_entry(step("Ending"))));
}
