// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Numbers and conditions of attacks and blocks, copies of a card in a deck, targets that change to
//! a stated object, skipped steps and phases, and facts of the game (REQ-DSL-015). Synthetic cards
//! only (R5).
use super::super::test_support::{P1, P2, defs, format};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::combat::{AttackHost, BlockDeclaration, Declaration};
use crate::designations::{DayNight, DesignationHost};
use crate::interp::EvalContext;
use crate::permanent::AttackTarget;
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
    let mut def = match serde_json::from_value::<CardDefinitionDSL>(def) {
        Ok(def) => def,
        Err(why) => {
            eprintln!("refused: {why}");
            return true;
        }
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
    if !report.rejected.is_empty() {
        eprintln!("refused: {:?}", report.rejected);
        return true;
    }
    let faults = engine.get_card_support_report().remove(0).faults;
    if !faults.is_empty() {
        eprintln!("refused: {faults:?}");
    }
    !faults.is_empty()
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

fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":me()})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

/// Whether P1 can attack P2 with exactly these creatures.
fn attacks(w: &World, attackers: &[ObjectId]) -> bool {
    let mut w = w.clone();
    let rules = w.live_rules().unwrap();
    w.play.combat.prepare(rules, P2);
    let target = AttackTarget::Player(P2);
    let declaration: Declaration = attackers.iter().map(|&id| (id, target)).collect();
    crate::combat::check_declaration(&w, &declaration).is_ok()
}

/// Whether P2 can block `attacker` with exactly these creatures.
fn blocks(w: &World, attacker: ObjectId, blockers: &[ObjectId]) -> bool {
    let mut w = w.clone();
    let attack = crate::permanent::AttackState::Attacking(Some(AttackTarget::Player(P2)));
    w.permanents.set_attack(attacker, attack).unwrap();
    let rules = w.live_rules().unwrap();
    w.play.combat.prepare(rules, P2);
    let declaration: BlockDeclaration =
        blockers.iter().map(|&id| (id, [attacker].into())).collect();
    crate::combat::check_block_declaration(&w, &declaration).is_ok()
}

fn value(w: &World, key: &str) -> i64 {
    let ctx: EvalContext = super::environment::context(P1, w.permanents.ids()[0]);
    crate::interp::eval_value(w, &ctx, &ValueExpressionAST::Memory(key.into())).unwrap()
}

/// REQ-FMT-001. CR 100.2a. A card can state how many copies of it a deck can have.
#[test]
fn req_fmt_001_a_card_states_its_copy_limit() {
    for (max, fine, wrong) in [(json!("ANY"), 60, None), (json!(7), 7, Some(8))] {
        let mut def = serde_json::to_value(defs().remove(0)).unwrap();
        def["cardDefId"] = json!("test.many");
        def["faces"][0]["abilities"] =
            rule(json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_LIMIT","max":max}));
        let def: CardDefinitionDSL = serde_json::from_value(def).unwrap();
        let mut engine = crate::api::RulesEngine::new();
        let report = engine.register_card_definitions(vec![def.seal().unwrap()]);
        assert!(report.rejected.is_empty());
        let too_many = |n: u32| {
            let mut f = format(crate::format::TimeoutPolicy::AutoPass);
            f.deck.max_copies = 4;
            let deck = super::super::test_support::deck_of("test.many", n);
            let errors = engine.validate_deck(&deck, &f).errors;
            errors
                .iter()
                .any(|e| e.code == crate::format::DeckIssueCode::TooManyCopies)
        };
        assert!(!too_many(fine));
        assert!(wrong.is_none_or(too_many));
    }
}

/// REQ-TURN-002. CR 508.1c. A permission to attack despite defender can be about some players only.
#[test]
fn req_turn_002_attack_as_though_for_some_targets() {
    let (mut w, source) = main_phase();
    let wall = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let defender = json!([{"kind":"KEYWORD","abilityId":"test.defender","keyword":"DEFENDER"}]);
    set(&mut w, wall, defender);
    let turn = w.play.turns.clone();
    w.play.turns = turn.into_iter().map(|(p, _)| (p, 99)).collect();
    let with = |w: &World, target: Value| {
        let mut w = w.clone();
        let allowed = json!({"type":"RULE","kind":"ATTACK_AS_THOUGH","ignore":"DEFENDER",
            "attackers":creatures(),"attackTarget":target});
        set(&mut w, source, rule(allowed));
        attacks(&w, &[wall])
    };
    assert!(!attacks(&w, &[wall]));
    assert!(with(&w, json!({"ref":"EACH_OPPONENT"})));
    assert!(!with(&w, json!({"ref":"CONTROLLER"})));
}

/// REQ-TURN-002. CR 508.1d. A requirement that only another attacker sets off.
#[test]
fn req_turn_002_requirement_set_off_by_an_attacker() {
    let (mut w, source) = main_phase();
    let [a, b] = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    w.play.turns.insert(P1, 99);
    let follow = json!({"type":"RULE","kind":"ATTACK_REQUIREMENT","attackers":{"ref":"SELF"},
        "ifAttacking":creatures()});
    set(&mut w, b, rule(follow));
    assert!(attacks(&w, &[]));
    assert!(attacks(&w, &[b]));
    assert!(attacks(&w, &[a, b]));
    assert!(!attacks(&w, &[a]));
    // CR 508.1d. Not if it isn't able to.
    w.permanents.set_tapped(b, true).unwrap();
    assert!(attacks(&w, &[a]));
    let _ = source;
}

/// REQ-TURN-002. CR 508.1h. An attack cost with a number about each attacker.
#[test]
fn req_turn_002_attack_cost_of_each_attacker() {
    let (mut w, source) = main_phase();
    let [plain, marked] = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let amount = json!({"ATTR":{"ref":"AFFECTED","attr":{"COUNTERS":"+1/+1"}}});
    let cost = json!({"type":"RULE","kind":"ATTACK_COST","attackers":creatures(),
        "genericAmount":amount,"per":"EACH_ATTACKER"});
    assert!(!refused("Enchantment", rule(cost.clone())));
    set(&mut w, source, rule(cost));
    let counters = json!({"op":"PUT_COUNTERS","objects":creatures(),"kind":"+1/+1",
        "count":{"LITERAL":3}});
    run(&mut w, marked, counters);
    let [one] = [plain];
    let taken = json!({"op":"REMOVE_COUNTERS","objects":{"ref":"SELF"},"kind":"+1/+1",
        "count":{"LITERAL":3}});
    run(&mut w, one, taken);
    let rules = w.live_rules().unwrap();
    w.play.combat.prepare(rules, P2);
    let price = |id| {
        let declaration = Declaration::from([(id, AttackTarget::Player(P2))]);
        serde_json::to_value(crate::combat::attack_costs(&w, &declaration)).unwrap()
    };
    assert_eq!(price(plain), json!([]));
    assert_eq!(price(marked), json!([{"cost":"PAY_MANA","mana":"{3}"}]));
}

/// REQ-TURN-002. CR 509.1b-c. Numbers of blockers in a restriction, a requirement and a capacity.
#[test]
fn req_turn_002_numbers_of_blockers() {
    let (mut w, source) = main_phase();
    let attacker = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let [a, b, c] = [(); 3].map(|()| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    let with = |v: Value| {
        let mut w = w.clone();
        assert!(!refused("Enchantment", rule(v.clone())), "{v}");
        set(&mut w, source, rule(v));
        w
    };
    let most = with(json!({"type":"RULE","kind":"BLOCK_RESTRICTION","maxBlockers":1}));
    assert!(blocks(&most, attacker, &[a]));
    assert!(!blocks(&most, attacker, &[a, b]));
    let named = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"CONTROLLED_BY","player":me()}]});
    let two = with(
        json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","perAttacker":true,
        "attackers":named,"minBlockers":2}),
    );
    assert!(!blocks(&two, attacker, &[a]));
    assert!(blocks(&two, attacker, &[a, b]));
    assert!(blocks(&two, attacker, &[a, b, c]));
    let one = with(
        json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","perAttacker":true,
        "attackers":named,"minBlockers":1,"maxBlockers":1}),
    );
    assert!(!blocks(&one, attacker, &[]));
    assert!(blocks(&one, attacker, &[c]));
    assert!(!blocks(&one, attacker, &[a, b]));
    let more = with(json!({"type":"RULE","kind":"BLOCK_CAPACITY",
        "additional":{"COUNT":creatures()}}));
    let rules = more.live_rules().unwrap();
    let entry = &rules.entries(fineprint_dsl::ability::RuleKind::BlockCapacity)[0];
    let creatures = more.permanents.ids().len() as u64;
    let additional = entry.modification.params["additional"].as_u64().unwrap();
    assert!(additional >= 4 && additional <= creatures);
}

/// REQ-TURN-003. CR 614.10. A rule skips the upkeep step.
#[test]
fn req_turn_003_upkeep_step_skipped_by_a_rule() {
    use crate::turn::TurnHost;
    let (mut w, source) = main_phase();
    let skip = json!({"type":"RULE","kind":"SKIP","step":"UPKEEP","players":me()});
    assert!(!refused("Enchantment", rule(skip.clone())));
    set(&mut w, source, rule(skip));
    assert!(w.skip_upkeep_step(P1).unwrap());
    assert!(!w.skip_draw_step(P1).unwrap());
    assert!(!w.skip_upkeep_step(P2).unwrap());
    let skip = json!({"type":"RULE","kind":"SKIP","step":"UNTAP","players":me()});
    assert!(!refused("Enchantment", rule(skip.clone())));
    set(&mut w, source, rule(skip));
    assert!(w.skip_untap_step(P1).unwrap() && !w.skip_upkeep_step(P1).unwrap());
    assert!(!w.skip_untap_step(P2).unwrap());
}

/// REQ-DSL-013. CR 101.2. Bans on turning face up and on becoming night.
#[test]
fn req_dsl_013_bans_on_facing_up_and_on_night() {
    let (mut w, source) = main_phase();
    let hidden = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    run(
        &mut w,
        hidden,
        json!({"op":"TURN_FACE_DOWN","objects":{"ref":"SELF"}}),
    );
    assert!(w.permanents.get(hidden).unwrap().status().face_down);
    let up = json!({"op":"TURN_FACE_UP","objects":{"ref":"SELF"}});
    let ban = json!({"type":"RULE","kind":"PROHIBITION","action":"TURN_FACE_UP",
        "objects":{"zones":["BATTLEFIELD"]}});
    assert!(!refused("Enchantment", rule(ban.clone())));
    let mut banned = w.clone();
    set(&mut banned, source, rule(ban));
    run(&mut banned, hidden, up.clone());
    assert!(banned.permanents.get(hidden).unwrap().status().face_down);
    run(&mut w, hidden, up);
    assert!(!w.permanents.get(hidden).unwrap().status().face_down);

    let ban = json!({"type":"RULE","kind":"PROHIBITION","action":"BECOME_NIGHT"});
    assert!(!refused("Enchantment", rule(ban.clone())));
    let mut banned = w.clone();
    set(&mut banned, source, rule(ban));
    for (w, night) in [(&mut banned, false), (&mut w, true)] {
        crate::designations::set_day_night_to(w, DayNight::Day).unwrap();
        crate::designations::set_day_night_to(w, DayNight::Night).unwrap();
        assert_eq!(w.day_night() == DayNight::Night, night);
    }
}

/// REQ-DSL-015. CR 701.15. Creatures are no longer goaded, and a static ability reads who is.
#[test]
fn req_dsl_015_goad_ends_and_is_read() {
    let (mut w, source) = main_phase();
    let attacker = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let goaded = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let itself = json!({"ref":"SELF"});
    let ban = json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":{"zones":["BATTLEFIELD"],
        "pred":"HAS_DESIGNATION","kind":"GOADED"}});
    assert!(!refused("Enchantment", rule(ban.clone())));
    set(&mut w, source, rule(ban));
    assert!(blocks(&w, attacker, &[goaded]));
    run(&mut w, goaded, json!({"op":"GOAD","objects":itself}));
    assert!(!AttackHost::goaded_by(&w, goaded).is_empty());
    assert!(!blocks(&w, attacker, &[goaded]));
    let ends = json!({"op":"GOAD","objects":itself,"ends":true});
    round_trip(&ends);
    run(&mut w, goaded, ends);
    assert!(AttackHost::goaded_by(&w, goaded).is_empty());
    assert!(blocks(&w, attacker, &[goaded]));
}

/// REQ-DSL-015. CR 508.1, 119.3, 111.1. Facts about attackers, tokens and life gained.
#[test]
fn req_dsl_015_facts_of_the_combat_and_the_game() {
    use crate::combat::AttackState;
    let (mut w, source) = main_phase();
    let attacker = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let asks = |key: &str| {
        json!({"kind":"TRIGGERED","abilityId":format!("test.{key}"),
            "trigger":{"mode":"PHASE_STEP","step":"END","whose":me()},
            "condition":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":key},"rhs":{"LITERAL":1}},
            "effect":[{"op":"DRAW","player":me(),"count":{"LITERAL":1}}]})
    };
    let keys = ["combat.attackers", "controller.attackedWith.token"];
    set(&mut w, source, json!(keys.map(asks)));
    w.queue_attack_triggers(&Declaration::from([(attacker, AttackTarget::Player(P2))]));
    assert_eq!(value(&w, "combat.attackers"), 1);
    assert_eq!(value(&w, "controller.attackedWith.token"), 0);
    w.finish_combat();
    assert_eq!(value(&w, "combat.attackers"), 0);
    let gain = json!({"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":3}});
    run(&mut w, source, gain);
    assert_eq!(value(&w, "controller.lifeGainedThisGame"), 3);
    assert_eq!(value(&w, "controller.dungeonsCompleted"), 0);
    assert_eq!(value(&w, "controller.unlockedDoors"), 0);
}

/// REQ-DSL-013, REQ-DSL-015. Malformed shapes are refused.
#[test]
fn req_dsl_013_malformed_numbers_and_bans_are_refused() {
    for v in [
        json!({"op":"GOAD","objects":mine(),"ends":false}),
        json!({"op":"CHANGE_TARGETS","objects":mine(),"to":1}),
    ] {
        unreadable(v);
    }
    round_trip(
        &json!({"op":"CHANGE_TARGETS","objects":{"ref":"TARGET","slot":0},
        "to":{"ref":"SELF"}}),
    );
    for v in [
        json!({"kind":"ZONE_RULE","action":"DECK_LIMIT","max":0}),
        json!({"kind":"ZONE_RULE","action":"DECK_LIMIT","max":"MANY"}),
        json!({"kind":"ZONE_RULE","action":"DECK_LIMIT"}),
        json!({"kind":"BLOCK_RESTRICTION","maxBlockers":1,"attackers":creatures()}),
        json!({"kind":"BLOCK_REQUIREMENT","minBlockers":2,"attackers":creatures()}),
        json!({"kind":"BLOCK_REQUIREMENT","minBlockers":3,"maxBlockers":2,"perAttacker":true,
            "attackers":creatures()}),
        json!({"kind":"BLOCK_CAPACITY","additional":"MANY"}),
        json!({"kind":"ATTACK_REQUIREMENT","ifAttacking":creatures(),"goaded":true}),
        json!({"kind":"SKIP","step":"END"}),
        json!({"kind":"PROHIBITION","action":"TURN_FACE_UP"}),
        json!({"kind":"PROHIBITION","action":"BECOME_NIGHT","objects":creatures()}),
        json!({"kind":"TRIGGER_RULE","action":"ADDITIONAL","combat":true}),
    ] {
        let mut v = v;
        v["type"] = json!("RULE");
        assert!(refused("Enchantment", rule(v.clone())), "{v}");
    }
}
