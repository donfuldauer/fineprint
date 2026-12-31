// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What attackers did and had to do, what lethal damage is, abilities that remember their modes,
//! and other rules and facts (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceTarget};
use crate::combat::{BlockDeclaration, Declaration};
use crate::interp::{EvalContext, InterpEnv};
use crate::permanent::AttackTarget;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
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

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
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

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    crate::interp::eval_value(w, &super::environment::context(P1, source), &v).unwrap()
}

fn holds(w: &World, id: ObjectId, test: &Value) -> bool {
    let test: PredicateAST = serde_json::from_value(test.clone()).unwrap();
    let view = InterpEnv::object(w, id).unwrap();
    let ctx = super::environment::context(P1, id);
    crate::interp::eval_predicate_object(w, &ctx, &test, &view).unwrap()
}

fn designated(kind: &str) -> Value {
    json!({"pred":"HAS_DESIGNATION","kind":kind})
}

/// An ability of `kind` whose effect asks for `test`, so that the match keeps the record.
fn asking(test: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.asks",
        "trigger":{"mode":"PHASE_STEP","step":"END","whose":me()},
        "interveningIf":test,"effect":[gain(json!({"LITERAL":1}))]}])
}

fn about_itself(kind: &str) -> Value {
    json!({"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},"lhs":{"COUNT":{"zones":["BATTLEFIELD"],
        "op":"AND","conditions":[{"pred":"SAME_AS","ref":"SELF"},designated(kind)]}}})
}

fn law(kind: &str, more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":kind,"players":{"players":"ALL_PLAYERS"}});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    rule(law)
}

fn activation(object: ObjectId) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: "test.use".into(),
    }
}

fn damage(w: &mut World, source: ObjectId, to: ObjectId, n: i64) {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![crate::interp::Referent::Object(to)]);
    run_as(
        w,
        &ctx,
        json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":{"ref":"BOUND","var":"$it"},
            "amount":{"LITERAL":n}}),
    );
}

fn on_battlefield(w: &World, id: ObjectId) -> bool {
    w.permanents.get(id).is_some()
}

/// REQ-SBA-001. CR 120.6, 704.5g. Lethal damage by power, and only from a single source.
#[test]
fn req_sba_001_other_measures_of_lethal_damage() {
    let (mut w, source) = main_phase();
    let [one, two] = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Artifact"));
    let big = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let f = face(&mut w, big);
    f.power = Some(ValueExpressionAST::Literal(4));
    f.toughness = Some(ValueExpressionAST::Literal(3));
    live(&mut w);
    let after = |name: &str, hits: &[(ObjectId, i64)]| {
        let mut w = w.clone();
        let r = rule(json!({"type":"RULE","kind":"SBA_RULE","rule":name,
            "objects":creatures()}));
        assert!(!refused("Enchantment", r.clone()));
        set(&mut w, source, r);
        for &(from, n) in hits {
            damage(&mut w, from, big, n);
        }
        w.sba_pass(&mut ChoiceContext::auto_default()).unwrap();
        on_battlefield(&w, big)
    };
    assert!(after("LETHAL_BY_POWER", &[(one, 3)]));
    assert!(!after("LETHAL_BY_POWER", &[(one, 4)]));
    assert!(after("LETHAL_SINGLE_SOURCE", &[(one, 2), (two, 2)]));
    assert!(!after("LETHAL_SINGLE_SOURCE", &[(one, 2), (one, 1)]));
}

/// REQ-TURN-002. CR 508.1c, 509.1b. Restrictions of described players, ignored landwalk, and
/// attacks without tapping.
#[test]
fn req_turn_002_restrictions_and_permissions_of_combat() {
    let (mut w, source) = main_phase();
    let attacker = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let [a, b] = [(); 2].map(|()| put(&mut w, P2, ZoneKind::Battlefield, "Creature"));
    let poor = |most: i64| {
        law(
            "ATTACK_RESTRICTION",
            json!({"attackers":creatures(),"players":{"pred":"COMPARE","cmp":"LE",
                "lhs":{"PLAYER_ATTR":{"ref":"AFFECTED","attr":"HAND_SIZE"}},"rhs":{"LITERAL":most}}}),
        )
    };
    assert!(!refused("Enchantment", poor(3)));
    for (most, free) in [(-1, true), (99, false)] {
        let mut w = w.clone();
        set(&mut w, source, poor(most));
        assert_eq!(attacks(&w, &[attacker]), free);
    }
    let forest = put(&mut w, P2, ZoneKind::Battlefield, "Land");
    face(&mut w, forest).subtypes = vec!["Forest".into()];
    let walk = json!([{"kind":"KEYWORD","abilityId":"test.walk","keyword":"LANDWALK",
        "params":{"types":["Forest"]}}]);
    set(&mut w, attacker, walk);
    assert!(!blocks(&w, attacker, &[a]));
    face(&mut w, a).subtypes = vec!["Elf".into()];
    let elves = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Elf"}});
    let lift = law("EVASION", json!({"ignoreLandwalk":"ALL","blockers":elves}));
    assert!(!refused("Enchantment", lift.clone()));
    set(&mut w, source, lift);
    assert!(blocks(&w, attacker, &[a]) && !blocks(&w, attacker, &[b]));
    let calm = law(
        "ATTACK_AS_THOUGH",
        json!({"ignore":"TAPPING","attackers":creatures()}),
    );
    assert!(!refused("Enchantment", calm.clone()));
    set(&mut w, source, calm);
    let rules = w.live_rules().unwrap();
    w.play.combat.prepare(rules, P2);
    let candidates = crate::combat::AttackHost::candidates(&w);
    assert!(
        candidates
            .iter()
            .any(|c| c.id == attacker && c.has_vigilance)
    );
}

/// REQ-DSL-003. CR 508.1, 508.6, 701.15b. Designations and numbers about the attackers.
#[test]
fn req_dsl_003_what_attackers_did() {
    use crate::combat::AttackState;
    let (mut w, source) = main_phase();
    let [one, two, forced] = [(); 3].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let battle = put(&mut w, P2, ZoneKind::Battlefield, "Battle");
    w.sba_env.set_battle_protector(battle, P2);
    let kinds = ["attackingBattle", "attackedBattleThisTurn", "hadToAttack"];
    for kind in kinds {
        assert!(!refused("Creature", asking(about_itself(kind))), "{kind}");
    }
    let growth = |amount: Value| {
        json!([{"kind":"STATIC","abilityId":"test.grows","effects":[{"type":"CHAR","layer":"7c",
            "affected":itself(),"modification":{"op":"MODIFY_PT","power":amount,"toughness":0}}]}])
    };
    let times = json!({"MEMORY":"source.attacksThisGame"});
    assert!(!refused("Creature", growth(times.clone())));
    let shielded = json!([{"kind":"STATIC","abilityId":"test.shield",
        "condition":designated("attackedBattleThisTurn"),"effects":[{"type":"CHAR","layer":"6",
        "affected":itself(),"modification":{"op":"ADD_KEYWORD","keyword":"INDESTRUCTIBLE"}}]}]);
    assert!(!refused("Creature", shielded));
    set(&mut w, one, growth(times.clone()));
    let mut asks = asking(about_itself(kinds[0]));
    for kind in &kinds[1..] {
        let mut more = asking(about_itself(kind));
        more[0]["abilityId"] = json!(kind);
        asks.as_array_mut().unwrap().push(more[0].take());
    }
    set(&mut w, two, asks);
    let must = law("ATTACK_REQUIREMENT", json!({"attackers":itself()}));
    set(&mut w, forced, must);
    let rules = w.live_rules().unwrap();
    w.play.combat.prepare(rules, P2);
    w.begin_phase(Phase::Combat).unwrap();
    let attack = Declaration::from([
        (one, AttackTarget::Permanent(battle)),
        (forced, AttackTarget::Player(P2)),
    ]);
    for (&id, &target) in &attack {
        AttackState::set_attacking(&mut w, id, target);
    }
    w.queue_attack_triggers(&attack);
    live(&mut w);
    assert_eq!(value(&w, one, times.clone()), 1);
    assert_eq!(InterpEnv::object(&w, one).unwrap().power, Some(3));
    for kind in &kinds[..2] {
        assert!(holds(&w, one, &designated(kind)), "{kind}");
        assert!(!holds(&w, forced, &designated(kind)), "{kind}");
    }
    let had_to = designated("hadToAttack");
    assert!(holds(&w, forced, &had_to) && !holds(&w, one, &had_to));
    assert!(on_battlefield(&w, source));
    w.finish_combat();
    assert!(!holds(&w, forced, &had_to) && holds(&w, one, &designated(kinds[1])));
    w.begin_turn(P2).unwrap();
    assert!(!holds(&w, one, &designated(kinds[1])));
    assert_eq!(value(&w, one, times), 1);
}

/// REQ-DSL-003. CR 502.3. Whether a permanent started the turn untapped.
#[test]
fn req_dsl_003_started_the_turn_untapped() {
    let (mut w, source) = main_phase();
    let [up, down] = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let asks = asking(about_itself("startedTurnUntapped"));
    assert!(!refused("Creature", asks.clone()));
    set(&mut w, source, asks);
    w.permanents.set_tapped(down, true).unwrap();
    w.begin_turn(P1).unwrap();
    w.permanents.set_tapped(up, true).unwrap();
    w.permanents.set_tapped(down, false).unwrap();
    let test = designated("startedTurnUntapped");
    assert!(holds(&w, up, &test) && !holds(&w, down, &test));
}

/// REQ-DSL-003. CR 508.6. Players who are being attacked, and who were attacked in this step.
#[test]
fn req_dsl_003_attacked_and_unattacked_players() {
    use crate::combat::AttackState;
    let (mut w, source) = main_phase();
    let attacker = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let left = json!({"MEMORY":"controller.unattackedOpponents"});
    let step = json!({"MEMORY":"controller.attackedThisStep"});
    let asks =
        |key: &Value| asking(json!({"pred":"COMPARE","cmp":"GE","lhs":key,"rhs":{"LITERAL":1}}));
    for key in [&left, &step] {
        assert!(!refused("Creature", asks(key)), "{key}");
    }
    set(&mut w, source, asks(&step));
    assert_eq!(value(&w, source, left.clone()), 1);
    w.begin_phase(Phase::Combat).unwrap();
    AttackState::set_attacking(&mut w, attacker, AttackTarget::Player(P2));
    assert_eq!(value(&w, source, left), 0);
    w.queue_attack_triggers(&Declaration::from([(attacker, AttackTarget::Player(P2))]));
    assert!(w.play.combat.attacked_this_step.contains(&P2));
}

/// REQ-EVENT-002. CR 508.6, 603.2c. One triggering has all the players that were attacked.
#[test]
fn req_event_002_all_attacked_players() {
    let (mut w, source) = main_phase();
    let attackers = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.raid","trigger":{"mode":"EVENT",
        "event":{"kind":"ATTACKS","batch":"ONE_OR_MORE","subject":creatures(),
            "bind":{"defenders":"$attacked"}}},
        "effect":[{"op":"DRAW","player":{"ref":"BOUND","var":"$attacked"},"count":{"LITERAL":1}}]}]);
    assert!(!refused("Enchantment", ability.clone()));
    set(&mut w, source, ability);
    let events: Vec<_> = attackers
        .iter()
        .map(|&id| {
            crate::triggers::TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::Attacks])
                .with_object(Some(id), Some(id))
                .with_field("defender", crate::triggers::EventField::Player(P2))
        })
        .collect();
    w.detect_events(&events).unwrap();
    assert_eq!(w.play.waiting.len(), 1);
    let bound = &w.play.waiting[0].0.bindings["$attacked"];
    assert_eq!(*bound, crate::triggers::EventField::Players(vec![P2]));
}

/// REQ-EVENT-002. CR 701.8a. Whose spell or ability destroyed a permanent.
#[test]
fn req_event_002_who_destroyed_the_permanent() {
    let (mut w, source) = main_phase();
    let watch = json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
        "event":{"kind":"DESTROYED","filters":{"byPlayer":{"pred":"SAME_AS","ref":"EACH_OPPONENT"}},
            "bind":{"byPlayer":"$destroyer"}}},"effect":[gain(json!({"LITERAL":1}))]}]);
    assert!(!refused("Enchantment", watch.clone()));
    set(&mut w, source, watch);
    for (by, cause, expected) in [
        (P1, ZoneChangeCause::Destroy, 0),
        (P2, ZoneChangeCause::StateBasedDestroy, 0),
        (P2, ZoneChangeCause::Destroy, 1),
    ] {
        let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        w.play.hooks.current = Some(super::environment::context(by, source));
        let batch = crate::events::EventBatch::from_events(vec![GameEvent::ZoneChange {
            object: relic,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause,
        }]);
        crate::effects::EffectHost::emit(&mut w, &mut ChoiceContext::auto_default(), batch)
            .unwrap();
        assert_eq!(w.play.waiting.len(), expected, "{cause:?}");
    }
}

/// REQ-DSL-003. CR 400.7, 506.1. Cards put into the graveyard during this combat phase.
#[test]
fn req_dsl_003_put_into_a_zone_this_combat() {
    let (mut w, _) = main_phase();
    let test = json!({"pred":"PUT_INTO_ZONE_THIS_TURN","from":"BATTLEFIELD","thisCombat":true});
    let ast: PredicateAST = serde_json::from_value(test.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ast).unwrap(), test);
    let bury = |w: &mut World| {
        let id = put(w, P1, ZoneKind::Battlefield, "Creature");
        let step =
            json!({"op":"SACRIFICE","selector":itself(),"player":me(),"count":{"LITERAL":1}});
        let before = w.zones.contents(ZoneId::Graveyard(P1));
        run(w, id, step);
        let mut now = w.zones.contents(ZoneId::Graveyard(P1));
        now.retain(|id| !before.contains(id));
        now[0]
    };
    let early = bury(&mut w);
    assert!(!holds(&w, early, &test));
    w.begin_phase(Phase::Combat).unwrap();
    let late = bury(&mut w);
    assert!(holds(&w, late, &test) && !holds(&w, early, &test));
    w.begin_phase(Phase::PostcombatMain).unwrap();
    assert!(!holds(&w, late, &test));
}

/// REQ-DSL-005. CR 601.2c, 205.3m. A second target without a creature type of the first.
#[test]
fn req_dsl_005_targets_without_a_common_creature_type() {
    let (mut w, _) = main_phase();
    let [elf, scout, cat] = [&["Elf"][..], &["Elf", "Scout"], &["Cat"]].map(|types| {
        let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        face(&mut w, id).subtypes = types.iter().map(|t| (*t).into()).collect();
        id
    });
    live(&mut w);
    let all = [elf, scout, cat].map(ChoiceTarget::Object);
    let previous = json!({"shares":"NO_CREATURE_TYPE","different":true});
    let slot: fineprint_dsl::ability::TargetSlotAST = serde_json::from_value(json!({"slot":1,
        "min":1,"max":1,"previous":previous,"selector":creatures()}))
    .unwrap();
    let request = crate::choice::TargetSlot {
        min: 1,
        max: 1,
        legal: all.to_vec(),
        current: vec![],
        groups: w.target_partitions(&slot, &all),
        previous: slot.previous,
        distinct_groups: false,
        constraint: None,
    }
    .constrain();
    let fits = |a, b| request.follows(Some(&[ChoiceTarget::Object(a)]), &[ChoiceTarget::Object(b)]);
    assert!(fits(elf, cat) && fits(cat, scout));
    assert!(!fits(elf, scout) && !fits(cat, cat));
}

/// REQ-CAST-001. CR 602.2, 508.7a. Only the attacked player activates, and the attack is
/// redirected to a player.
#[test]
fn req_cast_001_only_the_attacked_player_activates() {
    use crate::combat::AttackState;
    let (mut w, _) = main_phase();
    let beast = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let ability = |only: Value| {
        json!([{"kind":"ACTIVATED","abilityId":"test.use","activators":"ATTACKED_PLAYER",
            "cost":[{"cost":"PAY_MANA","mana":"{0}"}],"effect":[{"op":"NATIVE_EFFECT",
            "id":"native.combat.reselect_attack","version":1,
            "params":{"objects":itself(),"onlyPlayers":only}}]}])
    };
    assert!(!refused("Creature", ability(json!(true))));
    set(&mut w, beast, ability(json!(true)));
    let can = |w: &World, p| w.priority_actions(p).contains(&activation(beast));
    assert!(!can(&w, P1) && !can(&w, P2));
    w.begin_phase(Phase::Combat).unwrap();
    AttackState::set_attacking(&mut w, beast, AttackTarget::Player(P2));
    let facts = |p| {
        let (_, a, _) = w.activation_with_key(beast, "test.use").unwrap();
        w.facts(p, beast, &a).permitted_activators.unwrap()
    };
    assert_eq!(facts(P2), [P2]);
}

/// REQ-CAST-001. CR 700.2. An activated ability with modes that can be chosen once each.
#[test]
fn req_cast_001_modes_that_have_not_been_chosen() {
    let (mut w, _) = main_phase();
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let ability = |period: &str| {
        json!([{"kind":"ACTIVATED","abilityId":"test.use","cost":[{"cost":"PAY_MANA","mana":"{0}"}],
            "effect":[],"modes":{"min":1,"max":1,"oncePer":period,"modes":[
                {"id":"m0","effect":[gain(json!({"LITERAL":1}))]},
                {"id":"m1","effect":[gain(json!({"LITERAL":5}))]}]}}])
    };
    assert!(!refused("Artifact", ability("TURN")));
    assert!(refused("Artifact", ability("LAST_COMBAT")));
    let life = |w: &World| w.game.player(P1).unwrap().life();
    for (period, again) in [("OBJECT", false), ("TURN", true)] {
        let mut w = w.clone();
        set(&mut w, relic, ability(period));
        let before = life(&w);
        for expected in [1, 6] {
            assert!(w.priority_actions(P1).contains(&activation(relic)));
            let mut auto = ChoiceContext::auto_default();
            w.take_action(P1, &activation(relic), &mut auto).unwrap();
            w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
            live(&mut w);
            assert_eq!(life(&w) - before, expected);
        }
        assert!(!w.priority_actions(P1).contains(&activation(relic)));
        w.begin_turn(P1).unwrap();
        w.begin_phase(Phase::PrecombatMain).unwrap();
        live(&mut w);
        assert_eq!(w.priority_actions(P1).contains(&activation(relic)), again);
    }
}

/// REQ-CAST-001. CR 101.1. A power-up ability can be activated an additional time.
#[test]
fn req_cast_001_power_up_an_additional_time() {
    let (mut w, source) = main_phase();
    let hero = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let power_up = json!([{"kind":"KEYWORD","abilityId":"test.use","keyword":"POWER_UP","params":{
        "cost":{"cost":"PAY_MANA","mana":"{1}"},"ability":{"kind":"ACTIVATED","abilityId":"test.other",
        "cost":[{"cost":"PAY_MANA","mana":"{1}"}],"effect":[gain(json!({"LITERAL":1}))]}}}]);
    set(&mut w, hero, power_up);
    let again = law(
        "TIMING_PERMISSION",
        json!({"action":"POWER_UP_AGAIN","objects":creatures()}),
    );
    assert!(!refused("Enchantment", again.clone()));
    let extras = |w: &World| {
        let abilities = w.activated_abilities(hero, None);
        abilities
            .iter()
            .map(|a| w.power_up_extras(P1, hero, &a.base.ability_id))
            .collect::<Vec<_>>()
    };
    assert!(extras(&w).iter().all(|n| *n == 0));
    set(&mut w, source, again);
    assert!(extras(&w).contains(&1));
}

/// REQ-DSL-014. CR 702.184c, 609.4. Power added for stationing can be a value.
#[test]
fn req_dsl_014_added_power_is_a_value() {
    let (mut w, _) = main_phase();
    let pilot = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let twice = json!({"MATH":{"op":"MUL","lhs":{"LITERAL":2},
        "rhs":{"ATTR":{"ref":"SELF","attr":"POWER"}}}});
    let with = |amount: Value| {
        rule(
            json!({"type":"RULE","kind":"STATION_SUBSTITUTE","action":"ADD_POWER","players":me(),
            "amount":amount,"creatures":itself()}),
        )
    };
    assert!(!refused("Creature", with(twice.clone())));
    assert!(refused("Creature", with(json!("TWICE"))));
    set(&mut w, pilot, with(twice));
    assert_eq!(w.station_count(P1, pilot).unwrap(), 6);
}

/// REQ-DSL-015. CR 701.25a. A player looks at more cards when they surveil.
#[test]
fn req_dsl_015_more_cards_to_surveil() {
    let (mut w, source) = main_phase();
    for _ in 0..5 {
        put(&mut w, P1, ZoneKind::Library, "Creature");
    }
    let more = |n: Value| law("ZONE_RULE", json!({"action":"SURVEIL_EXTRA","amount":n}));
    assert!(!refused("Enchantment", more(json!(2))));
    assert!(refused("Enchantment", more(json!(0))));
    set(&mut w, source, more(json!(2)));
    let key = "action.surveil.looked";
    let look = json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":{
        "zones":["LIBRARY"],"pred":"OWNED_BY","player":me(),"count":{"LITERAL":1},
        "ordering":{"by":"ZONE_POSITION","direction":"ASC"}}});
    let mut session = crate::choice::ChoiceSession::start(w, move |w, c| {
        let ctx = super::environment::context(P1, source);
        let changed = w.replaced_scry(c, &ctx, &op(look.clone()))?;
        w.play.hooks.scry_replaced = changed.is_some_and(|step| {
            serde_json::to_value(step).unwrap()["objects"]["count"] == json!({"LITERAL":3})
        });
        Ok(())
    })
    .unwrap();
    while let Some(q) = session.pending().cloned() {
        let yes = ChoiceResponse::Yes;
        session.submit(q.request_id, yes).unwrap();
    }
    let crate::choice::Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    assert!(state.play.hooks.scry_replaced);
}

/// REQ-DSL-014. CR 702.82a. Devour X, where X is the number of creatures devoured.
#[test]
fn req_dsl_014_devour_the_number_devoured() {
    let devour = |more: Value| json!([{"kind":"KEYWORD","abilityId":"test.eat","keyword":"DEVOUR","params":more}]);
    assert!(!refused(
        "Creature",
        devour(json!({"n":1,"timesDevoured":true}))
    ));
    assert!(refused(
        "Creature",
        devour(json!({"n":1,"timesDevoured":3}))
    ));
}

/// REQ-TURN-003. CR 614.10. All the rest of the turn's phases of one kind are skipped.
#[test]
fn req_turn_003_skips_the_combat_phases_of_this_turn() {
    let skip = |all: Value| {
        json!([{"kind":"SPELL","abilityId":"test.skip","effect":[{"op":"NATIVE_EFFECT",
            "id":"native.turn.skip","version":1,
            "params":{"player":me(),"phase":"Combat","allOfThisTurn":all}}]}])
    };
    assert!(!refused("Sorcery", skip(json!(true))));
    assert!(refused("Sorcery", skip(json!(false))));
}

/// REQ-CAST-001. CR 106.6, 105.2. Mana that marks multicolored spells, or those of no such type.
#[test]
fn req_cast_001_mana_for_multicolored_or_non_human_creatures() {
    let land = |benefit: &str| {
        json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add",
            "version":1,"params":{"mana":"{G}","spellBenefit":benefit}}]}])
    };
    for fine in [
        "creature_counter:multicolored",
        "creature_counter:non-human",
    ] {
        assert!(!refused("Artifact", land(fine)), "{fine}");
    }
    assert!(refused(
        "Artifact",
        land("creature_counter:non-multicolored")
    ));
}

/// REQ-CAST-001. CR 113.6b, 601.2f. A spell that makes spells that target it cost more.
#[test]
fn req_cast_001_price_of_spells_that_target_this_spell() {
    let shield = |of: &str| {
        json!([{"kind":"STATIC","abilityId":"test.price","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"COST_INCREASE","players":{"players":"ALL_PLAYERS"},
            "cost":[{"cost":"PAY_MANA","mana":"{2}"}],
            "ifTargetMatches":{"zones":["STACK"],"pred":"SAME_AS","ref":of}}]}])
    };
    assert!(!refused("Sorcery", shield("SELF")));
}

/// REQ-ING-008. Malformed shapes are refused.
#[test]
fn req_ing_008_malformed_rules_of_combat_and_zones() {
    for (kind, more) in [
        ("SBA_RULE", json!({"rule":"LETHAL_BY_POWER"})),
        (
            "SBA_RULE",
            json!({"rule":"LETHAL_SINGLE_SOURCE","objects":creatures(),"limit":2}),
        ),
        ("ATTACK_AS_THOUGH", json!({"ignore":"TAPPING"})),
        ("TIMING_PERMISSION", json!({"action":"POWER_UP_AGAIN"})),
        ("ZONE_RULE", json!({"action":"SURVEIL_EXTRA"})),
    ] {
        let mut wrong = law(kind, more.clone());
        if kind == "SBA_RULE" {
            // These rules name objects and no players.
            let members = wrong[0]["effects"][0].as_object_mut().unwrap();
            members.remove("players");
        }
        assert!(refused("Enchantment", wrong), "{kind} {more}");
    }
    let test = json!({"pred":"PUT_INTO_ZONE_THIS_TURN","thisCombat":false});
    assert!(serde_json::from_value::<PredicateAST>(test).is_err());
}
