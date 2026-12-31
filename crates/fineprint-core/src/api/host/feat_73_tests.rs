// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Causes of triggered abilities, adapting, chance, copies of spells, protection from a name,
//! secret choices as a cost and further forms of older members (REQ-DSL-009, REQ-DSL-010,
//! REQ-EVENT-002). Synthetic cards only (R5).
use super::super::test_support::{P1, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, Proposal};
use crate::interp::EvalContext;

use crate::memory::ChoiceValue;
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

fn target() -> Value {
    json!({"ref":"TARGET","slot":0})
}

fn spell(steps: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":steps}])
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// A spell of `p` on the stack.
fn on_stack(w: &mut World, p: PlayerId, card_type: &str) -> ObjectId {
    let held = put(w, p, ZoneKind::Hand, card_type);
    let req = CastRequest {
        caster: p,
        object: held,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spell = w.put_on_stack(&req);
    w.finish_entry(&req, spell, &Proposal::default()).unwrap();
    spell
}

fn accept(card_type: &str, good: &[Value], bad: &[Value]) {
    for abilities in good {
        let fault = fault(card_type, abilities.clone());
        assert_eq!(fault, None, "{abilities}");
    }
    for abilities in bad {
        let fault = fault(card_type, abilities.clone());
        assert!(fault.is_some(), "{abilities}");
    }
}

fn n(number: i64) -> Value {
    json!({"LITERAL":number})
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn bound(var: &str) -> Value {
    json!({"ref":"BOUND","var":var})
}

fn gain() -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":n(1)})
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

fn slot(selector: Value) -> Value {
    json!({"slot":0,"selector":selector,"min":1,"max":1})
}

/// The abilities of a card with this one, which has these target slots, if any.
fn aimed(mut ability: Value, targets: Value) -> Value {
    if targets.as_array().is_some_and(|t| !t.is_empty()) {
        ability["targets"] = targets;
    }
    json!([ability])
}

fn trigger(event: Value, targets: Value, effect: Value) -> Value {
    let ability = json!({"kind":"TRIGGERED","abilityId":"test.when",
        "trigger":{"mode":"EVENT","event":event},"effect":effect});
    aimed(ability, targets)
}

fn activated(cost: Value, targets: Value, effect: Value) -> Value {
    let ability = json!({"kind":"ACTIVATED","abilityId":"test.act","cost":cost,"effect":effect});
    aimed(ability, targets)
}

fn tap() -> Value {
    json!([{"cost":"TAP_SOURCE"}])
}

fn until_end(effect: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[effect]})
}

fn at_least_one(value: Value) -> Value {
    json!({"pred":"COMPARE","cmp":"GE","lhs":value,"rhs":n(1)})
}

fn counters(w: &World, id: ObjectId) -> i64 {
    let count = json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":"+1/+1"}}});
    let count: ValueExpressionAST = serde_json::from_value(count).unwrap();
    crate::interp::eval_value(w, &super::environment::context(P1, id), &count).unwrap()
}

/// How many triggers wait after `f` that did not wait before.
fn hears(w: &mut World, f: impl FnOnce(&mut World)) -> usize {
    let before = w.play.waiting.len();
    f(w);
    w.play.waiting.len() - before
}

/// REQ-EVENT-002. CR 603.2. An ability that triggered because its source attacked or entered.
#[test]
fn req_event_002_cause_of_a_triggered_ability() {
    let copies = |cause: &str| {
        trigger(
            json!({"kind":"TRIGGERED","subject":creatures(),"filters":{"causedBy":cause},
                "bind":{"stackAbility":"$it"}}),
            json!([]),
            json!([{"op":"COPY_SPELL_OR_ABILITY","objects":bound("$it"),"newTargets":true}]),
        )
    };
    accept(
        "Enchantment",
        &[copies("ATTACKS"), copies("ENTERS")],
        &[copies("DIES")],
    );
}

/// REQ-DSL-010. CR 701.46a. The creature adapts once as though it had no +1/+1 counters.
#[test]
fn req_dsl_010_adapts_despite_its_counters() {
    let step = |objects: Value| {
        native(
            "native.counters.ignore_to_adapt",
            json!({"objects":objects}),
        )
    };
    accept(
        "Creature",
        &[activated(
            tap(),
            json!([slot(creatures())]),
            json!([step(target())]),
        )],
        &[],
    );
    let add = json!({"op":"PUT_COUNTERS","objects":itself(),"kind":"+1/+1","count":n(2)});
    let adapt = json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ",
        "lhs":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"+1/+1"}}},"rhs":n(0)},"then":[add]});
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    run(&mut w, id, adapt.clone());
    run(&mut w, id, adapt.clone());
    assert_eq!(counters(&w, id), 2);
    run(&mut w, id, step(itself()));
    run(&mut w, id, adapt.clone());
    assert_eq!(counters(&w, id), 4);
    run(&mut w, id, adapt);
    assert_eq!(counters(&w, id), 4);
}

/// REQ-EVENT-002. CR 701.9b. A random result is an event of the player who has it.
#[test]
fn req_event_002_chance_decided() {
    let watch = trigger(
        json!({"kind":"CHANCE_DECIDED","subject":me()}),
        json!([]),
        json!([gain()]),
    );
    accept("Creature", std::slice::from_ref(&watch), &[]);
    let (mut w, source) = main_phase();
    set(&mut w, source, watch);
    let roll = json!({"op":"RANDOM_TRIAL","player":me(),"action":"ROLL_DIE","sides":6,
        "count":n(1),"body":[gain()]});
    assert_eq!(hears(&mut w, |w| run(w, source, roll)), 1);
    assert_eq!(hears(&mut w, |w| run(w, source, gain())), 0);
}

/// REQ-DSL-009. CR 614.1a. The player's next roll has one more die and ignores one.
#[test]
fn req_dsl_009_the_next_roll_ignores_one() {
    let law = json!({"type":"RULE","kind":"ZONE_RULE","action":"NEXT_ROLL_IGNORES_ONE",
        "players":target()});
    let player = json!([slot(json!({"pred":"IS_PLAYER"}))]);
    accept(
        "Artifact",
        &[activated(tap(), player, json!([until_end(law.clone())]))],
        &[rule(law)],
    );
    let (mut w, source) = main_phase();
    let mine = json!({"type":"RULE","kind":"ZONE_RULE","action":"NEXT_ROLL_IGNORES_ONE",
        "players":me()});
    run(&mut w, source, until_end(mine));
    live(&mut w);
    let kept = |w: &World| w.play.hooks.flow.post.rule_effects().count();
    assert_eq!(kept(&w), 1);
    let roll = json!({"op":"RANDOM_TRIAL","player":me(),"action":"ROLL_DIE","sides":6,
        "count":n(1),"body":[gain()]});
    run(&mut w, source, roll);
    assert_eq!(kept(&w), 0);
}

/// REQ-DSL-009. CR 614.1a, 707.10. One more copy, however many copies the instruction makes.
#[test]
fn req_dsl_009_one_more_copy_of_a_spell() {
    let law = json!({"type":"RULE","kind":"ZONE_RULE","action":"COPY_SPELLS_ONCE_MORE",
        "players":me()});
    let mut odd = law.clone();
    odd["amount"] = n(2);
    accept("Enchantment", &[rule(law.clone())], &[rule(odd)]);
    let (mut w, source) = main_phase();
    let copied = on_stack(&mut w, P1, "Sorcery");
    set(&mut w, source, rule(law));
    let copy = json!({"op":"COPY_SPELL_OR_ABILITY","objects":bound("$it")});
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![crate::interp::Referent::Object(copied)]);
    run_as(&mut w, &ctx, copy.clone());
    assert_eq!(w.play.stack.len(), 3);
    let twice = json!({"op":"REPEAT","times":n(2),"body":[copy]});
    run_as(&mut w, &ctx, twice);
    assert_eq!(w.play.stack.len(), 6);
}

/// REQ-DSL-009. CR 702.16b. A player is protected from the name that the source keeps.
#[test]
fn req_dsl_009_player_protected_from_the_chosen_name() {
    let named = json!({"pred":"HAS_NAME","value":{"textToken":"chosenName"}});
    let law = json!({"type":"RULE","kind":"TARGETING_RULE","keyword":"PROTECTION",
        "sources":"ANY","target_player":me(),"quality":named.to_string()});
    accept("Enchantment", &[rule(law.clone())], &[]);
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, source, rule(law));
    let laws = |w: &World| {
        let rules = w.live_rules().unwrap();
        rules.applying(RuleKind::TargetingRule, P1).count()
    };
    assert_eq!(laws(&w), 0);
    w.memories
        .get_mut_or_default(source)
        .set_choice("chosenName", ChoiceValue::CardName("Test Name".into()));
    live(&mut w);
    assert_eq!(laws(&w), 1);
}

/// REQ-DSL-010. CR 601.2h. A choice made in secret is revealed as a cost.
#[test]
fn req_dsl_010_revealing_a_choice_as_a_cost() {
    let ability = |store: &str| {
        activated(
            json!([{"cost":"REVEAL_CHOICE","store":store},{"cost":"SACRIFICE",
                "selector":itself(),"count":n(1)}]),
            json!([]),
            json!([gain()]),
        )
    };
    accept("Enchantment", &[ability("chosenType")], &[ability("")]);
}

/// REQ-DSL-010. CR 701.3d. The mana value of the Equipment that is unattached as a cost is X.
#[test]
fn req_dsl_010_detaching_an_equipment_of_choice() {
    let object = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"HAS_SUBTYPE","value":{"name":"Equipment"}},
        {"pred":"MANA_VALUE","cmp":"EQ","value":"X"}]});
    let life = json!({"op":"GAIN_LIFE","player":me(),"amount":"X"});
    accept(
        "Creature",
        &[activated(
            json!([{"cost":"DETACH","object":object}]),
            json!([]),
            json!([life]),
        )],
        &[],
    );
    let equipment = json!({"cost":"DETACH","object":itself()});
    let cost: fineprint_dsl::ability::CostAST = serde_json::from_value(equipment.clone()).unwrap();
    assert_eq!(serde_json::to_value(cost).unwrap(), equipment);
}

/// REQ-DSL-010. CR 608.2h. What was attached to the permanent that was sacrificed as a cost.
#[test]
fn req_dsl_010_attachments_of_the_sacrificed_permanent() {
    let attach = json!({"op":"CHOOSE_FROM","bind":"$e","choice":{"chooser":me(),"kind":"OBJECTS",
        "min":n(1),"max":n(1),"candidates":{"SELECTOR":{"zones":["BATTLEFIELD"],"op":"AND",
            "conditions":[{"pred":"SAME_AS","ref":"BOUND","var":"$costSacrificedAttachments"},
                {"pred":"HAS_SUBTYPE","value":{"name":"Equipment"}}]}}},
        "body":[{"op":"ATTACH","objects":bound("$e"),"to":target()}]});
    accept(
        "Artifact",
        &[activated(
            json!([{"cost":"SACRIFICE","selector":itself(),"count":n(1)}]),
            json!([slot(creatures())]),
            json!([attach]),
        )],
        &[],
    );
}

/// REQ-DSL-009. CR 614.12. The next creature enters as a copy of the target.
#[test]
fn req_dsl_009_the_next_one_enters_as_a_copy() {
    let law = |once: Value| {
        json!({"type":"RULE","kind":"ZONE_RULE","action":"ENTER_AS_COPY","objects":creatures(),
            "copyOf":target(),"once":once})
    };
    let cast = |once: Value| {
        let mut abilities = spell(json!([until_end(law(once))]));
        abilities[0]["targets"] = json!([slot(creatures())]);
        abilities
    };
    accept("Sorcery", &[cast(json!(true))], &[cast(json!("yes"))]);
}

/// REQ-DSL-010. CR 610.3. An exile that lasts while another permanent stays.
#[test]
fn req_dsl_010_exiled_until_another_permanent_leaves() {
    let ability = |duration: &str| {
        activated(
            tap(),
            json!([slot(creatures()),{"slot":1,"selector":creatures(),"min":1,"max":1}]),
            json!([{"op":"EXILE_UNTIL","objects":target(),"duration":{"kind":duration},
                "whileOnBattlefield":{"ref":"TARGET","slot":1}}]),
        )
    };
    accept(
        "Artifact",
        &[ability("WHILE_SOURCE_ON_BATTLEFIELD")],
        &[ability("UNTIL_END_OF_TURN")],
    );
}

/// REQ-DSL-003. CR 510.2. The controller was dealt combat damage by enough sources of a type.
#[test]
fn req_dsl_003_controller_damaged_by_several_sources() {
    let dealt = json!({"HISTORY":{"DAMAGE_THIS_TURN":{"count":"SOURCES","combat":true,
        "source":{"pred":"HAS_SUBTYPE","value":{"name":"Elf"}},
        "recipient":{"pred":"SAME_AS","ref":"AFFECTED"}}}});
    let chosen = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_PERMANENT"},
        {"pred":"CONTROLLER_MATCHES","matches":at_least_one(dealt)}]});
    accept(
        "Creature",
        &[activated(
            tap(),
            json!([slot(chosen)]),
            json!([{"op":"GAIN_CONTROL","objects":target(),"duration":{"kind":"PERMANENT"}}]),
        )],
        &[],
    );
}

/// REQ-DSL-006. CR 603.12, 700.2. A reflexive trigger with modes.
#[test]
fn req_dsl_006_reflexive_trigger_with_modes() {
    let modes = json!({"min":0,"max":2,"modes":[
        {"id":"one","targets":[slot(creatures())],"effect":[{"op":"DESTROY","objects":target()}]},
        {"id":"two","effect":[gain()]}]});
    let entry = |step: Value| {
        trigger(
            json!({"kind":"ENTERS","subject":itself()}),
            json!([]),
            json!([step]),
        )
    };
    let payment = json!([{"cost":"PAY_MANA","mana":"{G}"}]);
    let good = json!({"op":"REFLEXIVE_TRIGGER","payment":payment,"modes":modes});
    let mut both = good.clone();
    both["effect"] = json!([gain()]);
    accept("Creature", &[entry(good)], &[entry(both)]);
}

/// REQ-CAST-001. CR 601.3, 614.1a. Permissions to cast with a condition or another destination.
#[test]
fn req_cast_001_more_words_of_a_permission() {
    let ability = |also: &str, exiled: bool| {
        let mut grant = json!({"op":"PLAY_PERMISSION_GRANT","objects":target(),
            "duration":{"kind":"UNTIL_END_OF_TURN"},"who":me(),"alsoAs":also});
        if exiled {
            grant["exileOnGraveyard"] = json!(true);
        }
        let card = json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
            {"pred":"OWNED_BY","player":me()},
            {"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}}]});
        activated(tap(), json!([slot(card)]), json!([grant]))
    };
    accept(
        "Creature",
        &[
            ability("CAST_WITHOUT_PAYING:TO_LIBRARY_BOTTOM", false),
            ability("CAST_ONLY:MORE_8_UNLESS_OWN_CREATURE_TARGET", true),
        ],
        &[ability("CAST_WITHOUT_PAYING:TO_NOWHERE", false)],
    );
}

/// REQ-EVENT-002. CR 106.12. How much mana of each color the land made.
#[test]
fn req_event_002_colors_of_the_mana_made() {
    let made = |key: &str| {
        trigger(
            json!({"kind":"ACTIVATED","subject":{"ref":"ENCHANTED"},
                "filters":{"tappedForMana":true},"bind":{key:"$made"}}),
            json!([]),
            json!([{"op":"IF","cond":at_least_one(
                json!({"MEMORY":"resolution.number.$made.white"})),"then":[gain()]}]),
        )
    };
    accept(
        "Enchantment",
        &[made("colorNumbers")],
        &[made("colourNumbers")],
    );
}

/// REQ-EVENT-002. CR 400.7. The object that a permanent was before it entered.
#[test]
fn req_event_002_what_the_permanent_was_before() {
    let returns = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
        "captures":{"$card":bound("$one")},
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS",
            "subject":{"pred":"CONTROLLED_BY","player":me()},
            "filters":{"formerObject":{"pred":"SAME_AS","ref":"BOUND","var":"$card"}},
            "bind":{"objectAfter":"$back"}}},
        "effect":[{"op":"PUT_COUNTERS","objects":bound("$back"),"kind":"+1/+1","count":n(2)}]});
    let exile = json!({"op":"EXILE_UNTIL","objects":target(),
        "duration":{"kind":"WHILE_SOURCE_ON_BATTLEFIELD"}});
    let each = json!({"op":"FOR_EACH","iterator":bound("$gone"),"bind":"$one","body":[returns]});
    let effect = json!([{"op":"FOLLOW_MOVE","bind":"$gone","body":[exile, each]}]);
    let entry = json!({"kind":"ENTERS","subject":itself()});
    accept(
        "Creature",
        &[trigger(entry, json!([slot(creatures())]), effect)],
        &[],
    );
}

/// REQ-DSL-005. CR 601.2c. Creatures of the opponents of the player chosen before.
#[test]
fn req_dsl_005_targets_of_the_opponents_of_a_target() {
    let ability = |previous: Value| {
        activated(
            tap(),
            json!([slot(json!({"pred":"IS_PLAYER"})),{"slot":1,"selector":creatures(),
                "previous":previous,"min":0,"max":3}]),
            json!([{"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"TARGET","slot":1}}]),
        )
    };
    accept(
        "Creature",
        &[ability(json!({"opponentControls":true}))],
        &[ability(json!({"opponentControls":"yes"}))],
    );
}

/// REQ-DSL-006. CR 700.2. Two abilities share which modes were chosen this turn.
#[test]
fn req_dsl_006_modes_shared_by_two_abilities() {
    let ability = |per: Option<&str>| {
        let mut set = json!({"min":1,"max":1,"onceGroup":"choice","modes":[
            {"id":"one","effect":[gain()]},
            {"id":"two","effect":[{"op":"DRAW","player":me(),"count":n(1)}]}]});
        if let Some(per) = per {
            set["oncePer"] = json!(per);
        }
        json!([{"kind":"TRIGGERED","abilityId":"test.when","modes":set,"effect":[],
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":itself()}}}])
    };
    accept("Creature", &[ability(Some("TURN"))], &[ability(None)]);
}

/// REQ-DSL-010. CR 608.2e. You and another player choose secretly at the same time.
#[test]
fn req_dsl_010_a_choice_of_two_players() {
    let ability = |more: Value| {
        let choice = native(
            "native.choice.each",
            json!({"players":me(),"andPlayers":more,"store":"n",
                "choice":{"chooser":me(),"kind":"NUMBER","min":n(1),"max":n(3)}}),
        );
        let same = json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ",
            "lhs":{"MEMORY":"n.max"},"rhs":{"MEMORY":"n.min"}},"then":[gain()]});
        activated(
            tap(),
            json!([slot(json!({"pred":"IS_PLAYER"}))]),
            json!([choice, same]),
        )
    };
    accept("Artifact", &[ability(target())], &[ability(json!(2))]);
}

/// REQ-DSL-009. CR 615.12. The damage of this spell alone can't be prevented or redirected.
#[test]
fn req_dsl_009_firm_damage_of_the_source() {
    let cast = |own: Value| {
        let law = json!({"type":"RULE","kind":"DAMAGE_RULE","action":"FIRM_DAMAGE",
            "objects":creatures(),"fromSelf":own});
        let hit = json!({"op":"DEAL_DAMAGE","source":itself(),"recipients":target(),
            "amount":n(3)});
        let mut abilities = spell(json!([until_end(law), hit]));
        abilities[0]["targets"] = json!([slot(creatures())]);
        abilities
    };
    accept("Sorcery", &[cast(json!(true))], &[cast(json!(1))]);
}

/// REQ-DSL-010. CR 608.2h. The total power of all creatures that were sacrificed as a cost.
#[test]
fn req_dsl_010_total_power_of_a_counted_sacrifice() {
    let mine = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"CONTROLLED_BY","player":me()}]});
    let life = json!({"op":"GAIN_LIFE","player":me(),
        "amount":{"MEMORY":"cost.object.sacrificed.totalPower"}});
    let cost = json!([{"cost":"SACRIFICE","selector":mine,"count":{"COUNT":mine}}]);
    accept(
        "Artifact",
        &[activated(cost, json!([]), json!([life]))],
        &[],
    );
}

/// REQ-DSL-004. CR 115.1. Whether a spell or ability has a target of a certain kind.
#[test]
fn req_dsl_004_a_target_of_a_chosen_spell() {
    let effect = json!([{"op":"IF","cond":{"pred":"TARGETS","of":target(),
        "matches":{"pred":"SAME_AS","ref":"CONTROLLER"}},"then":[gain()]}]);
    let targets = json!([{"slot":0,"selector":{"zones":["STACK"]},
        "stackKind":"SPELL_OR_ABILITY","min":1,"max":1}]);
    accept("Creature", &[activated(tap(), targets, effect)], &[]);
}
