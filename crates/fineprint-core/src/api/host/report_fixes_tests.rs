// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Mistakes that the authors of definitions met (REQ-ING-008, REQ-ING-010a, REQ-DSL-015).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::ChoiceResponse;
use crate::effects::StateHost;
use crate::interp::{AURA_CARD, EvalContext, InterpEnv, Referent, eval_predicate_object};
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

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
    let faults = engine.get_card_support_report().remove(0).faults;
    !report.rejected.is_empty() || !faults.is_empty()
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

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn cast_of(object: ObjectId, face_index: u32, mode: &str) -> ChoiceResponse {
    ChoiceResponse::InitiateCast {
        object,
        face_index,
        cast_mode: mode.into(),
    }
}

fn offers(w: &World, id: ObjectId, mode: &str) -> bool {
    w.priority_actions(P1).contains(&cast_of(id, 0, mode))
}

fn holds(w: &World, ctx: &EvalContext, id: ObjectId, test: &Value) -> bool {
    let test: PredicateAST = serde_json::from_value(test.clone()).unwrap();
    let view = InterpEnv::object(w, id).unwrap();
    eval_predicate_object(w, ctx, &test, &view).unwrap()
}

fn both(tests: Value) -> Value {
    json!({"op":"AND","conditions":tests})
}

fn a_type(name: &str) -> Value {
    json!({"pred":"HAS_CARD_TYPE","value":{"name":name}})
}

/// A spell with an additional cost, which gains life if `key` is 1.
fn paid(cost: Value, key: &str) -> Value {
    let test = json!({"pred":"COMPARE","lhs":{"MEMORY":key},"cmp":"EQ","rhs":{"LITERAL":1}});
    json!([{"kind":"STATIC","abilityId":"test.extra","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","cost":[cost],
            "keyword":"ADDITIONAL.test.extra","optional":false}]},
        {"kind":"SPELL","abilityId":"test.s","effect":[{"op":"IF","cond":test,"then":[
            {"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}]}])
}

/// REQ-ING-010a. CR 608.2h, 700.9. The trial of a spell knows the qualities of what was paid.
#[test]
fn req_ing_010a_trial_binds_the_qualities_of_a_payment() {
    let one = json!({"LITERAL":1});
    let discard = json!({"cost":"DISCARD","count":one,"selector":{"zones":["HAND"]}});
    assert!(!refused(
        "Sorcery",
        paid(discard, "cost.object.discarded.type.land")
    ));
    let modified =
        both(json!([{"pred":"IS_CREATURE"},{"pred":"HAS_DESIGNATION","kind":"MODIFIED"}]));
    let key = "cost.object.sacrificed.designation.modified";
    for test in [json!({"pred":"IS_CREATURE"}), modified] {
        let mut selector = test;
        selector["zones"] = json!(["BATTLEFIELD"]);
        let cost = json!({"cost":"SACRIFICE","count":one,"selector":selector});
        assert!(!refused("Sorcery", paid(cost, key)));
    }
}

/// REQ-ING-010a. CR 201.4, 614.1c. A permanent that asks for a card name of a narrow class.
#[test]
fn req_ing_010a_trial_has_a_name_for_every_entry_choice() {
    let not = |test: Value| json!({"op":"NOT","condition":test});
    let basic = json!({"pred":"HAS_SUPERTYPE","value":{"name":"Basic"}});
    for wanted in [
        both(json!([a_type("Land"), not(basic)])),
        both(json!([not(a_type("Creature")), not(a_type("Land"))])),
    ] {
        let ability = json!([{"kind":"REPLACEMENT","abilityId":"test.name",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"CHOOSE","store":"chosenName","choice":{"chooser":me(),
                "kind":"CARD_NAME","candidates":{"SELECTOR":wanted}}}]}]);
        assert!(!refused("Enchantment", ability), "{wanted}");
    }
}

/// REQ-ING-010a. CR 115.1, 508.1, 601.2i. Targets of a spell that depend on what happened.
#[test]
fn req_ing_010a_trial_stages_earlier_events() {
    let spell = |selector: Value, effect: Value| {
        json!([{"kind":"SPELL","abilityId":"test.s",
            "targets":[{"slot":0,"min":1,"max":1,"selector":selector}],"effect":[effect]}])
    };
    let target = json!({"ref":"TARGET","slot":0});
    let mut second = both(json!([{"pred":"IS_CARD_OR_TOKEN"},
        {"pred":"HAS_DESIGNATION","kind":"spellOfTurn.2"}]));
    second["zones"] = json!(["STACK"]);
    let counter = json!({"op":"COUNTER_SPELL","objects":target});
    assert!(!refused("Instant", spell(second, counter)));
    let attacker = both(json!([{"pred":"IS_PLAYER"},{"pred":"ATTACKED_THIS_TURN",
        "defender":{"players":"ALL_PLAYERS"},"includeControlledLuminaries":true}]));
    let lose = json!({"op":"LOSE_LIFE","player":target,"amount":{"LITERAL":1}});
    assert!(!refused("Instant", spell(attacker, lose)));
}

/// REQ-ING-008. CR 107.3a, 120.3c. Rules that play carries out are accepted.
#[test]
fn req_ing_008_rules_that_play_reads_are_accepted() {
    let flash = json!([{"kind":"STATIC","abilityId":"test.f","functionsIn":["HAND","STACK"],
        "effects":[{"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST","timing":"INSTANT",
            "objects":{"ref":"SELF"},"xMax":{"LITERAL":3}}]}]);
    assert!(!refused("Creature", flash));
    let mut walkers = a_type("Luminary");
    walkers["zones"] = json!(["BATTLEFIELD"]);
    assert!(!refused(
        "Enchantment",
        rule(
            json!({"type":"RULE","kind":"DAMAGE_RULE","action":"LEAVE_ONE_LOYALTY",
            "objects":walkers})
        )
    ));
}

/// REQ-LAYER-001. CR 113.6b, 702.119a. Emerge that a permanent gives to cards in graveyards.
#[test]
fn req_layer_001_emerge_given_in_a_graveyard() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    cost(&mut w, card, "{2}");
    let given = |w: &World| w.granted_keywords(card, &["EMERGE"]).len();
    assert_eq!(given(&w), 0);
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.e","effects":[{"type":"CHAR","layer":"6",
            "affected":{"zones":["GRAVEYARD"],"pred":"IS_CREATURE"},
            "modification":{"op":"ADD_KEYWORD","keyword":"EMERGE",
                "params":{"costFromMana":true}}}]}]),
    );
    assert_eq!(given(&w), 1);
}

/// REQ-DSL-003. CR 509.1. An attacker that nothing blocked is not among the blocked ones.
#[test]
fn req_dsl_003_blocked_or_been_blocked_since_the_last_upkeep() {
    let (mut w, source) = main_phase();
    let test =
        json!({"pred":"HAS_DESIGNATION","kind":"BLOCKED_OR_BEEN_BLOCKED_SINCE_YOUR_LAST_UPKEEP"});
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.t","condition":test,
        "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":me()},
        "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}]);
    face(&mut w, source).abilities = serde_json::from_value(ability).unwrap();
    let [free, met, blocker] =
        [P1, P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    w.record_struggles([free, met].into_iter());
    w.record_blocks(&crate::combat::BlockEvents {
        blocks: vec![blocker],
        blocks_creature: vec![(blocker, met)],
        becomes_blocked: vec![met],
        blocked_by: vec![(met, blocker)],
    });
    let ctx = super::environment::context(P1, source);
    for want in [true, false] {
        w.begin_step(Step::Upkeep).unwrap();
        let found = [free, met, blocker].map(|id| holds(&w, &ctx, id, &test));
        assert_eq!(found, [false, want, want]);
    }
}

/// REQ-EVENT-002. CR 700.2. A combat without a choice leaves none for "your last combat".
#[test]
fn req_event_002_modes_of_the_last_combat_only() {
    let (mut w, source) = main_phase();
    let key = (source, "test.modes".to_owned(), 0);
    w.begin_phase(Phase::Combat).unwrap();
    w.play.chosen_modes.insert(key.clone(), false);
    w.note_combat_choice(source, key.1.clone());
    w.begin_phase(Phase::PostcombatMain).unwrap();
    assert!(w.play.chosen_modes.contains_key(&key));
    // The combat of another player changes nothing.
    w.game.set_active_player(Some(P2)).unwrap();
    w.begin_phase(Phase::Combat).unwrap();
    w.begin_phase(Phase::PostcombatMain).unwrap();
    assert!(w.play.chosen_modes.contains_key(&key));
    w.game.set_active_player(Some(P1)).unwrap();
    w.begin_phase(Phase::Combat).unwrap();
    assert!(w.play.chosen_modes.contains_key(&key));
    w.begin_phase(Phase::PostcombatMain).unwrap();
    assert!(!w.play.chosen_modes.contains_key(&key));
}

/// REQ-CAST-001. CR 601.2f, 601.2i. A price for the first spell, with `spells` or `objects`.
#[test]
fn req_cast_001_first_spell_price_under_both_names() {
    for name in ["spells", "objects"] {
        let (mut w, source) = main_phase();
        let held = put(&mut w, P1, ZoneKind::Hand, "Instant");
        cost(&mut w, held, "{2}");
        assert!(!offers(&w, held, "NORMAL"));
        let mut law = json!({"type":"RULE","kind":"COST_REDUCTION","players":me(),
            "castOrdinal":1,"genericAmount":{"LITERAL":2}});
        law[name] = json!({"zones":["STACK"],"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}});
        set(&mut w, source, rule(law));
        assert!(offers(&w, held, "NORMAL"), "{name}");
        let first = w.proposed_view(P1, held, 0, "NORMAL").unwrap();
        w.play.cast.push((P1, first));
        assert!(!offers(&w, held, "NORMAL"), "{name}");
    }
}

/// REQ-CAST-001. CR 116.2b, 708.7. A face-down card can make its own disguise cost less.
#[test]
fn req_cast_001_own_price_of_turning_face_up() {
    let (mut w, _) = main_phase();
    let hidden = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let disguise = json!({"kind":"KEYWORD","abilityId":"test.d","keyword":"DISGUISE",
        "params":{"cost":{"cost":"PAY_MANA","mana":"{2}"}}});
    let less = json!({"kind":"STATIC","abilityId":"test.less","effects":[{"type":"RULE",
        "kind":"COST_REDUCTION","players":me(),"costKeyword":"TURN_FACE_UP",
        "objects":{"ref":"SELF"},"genericAmount":{"LITERAL":2}}]});
    w.permanents.set_face_down(hidden, true).unwrap();
    w.set_face_down_profile(hidden, "DISGUISE").unwrap();
    let able = |w: &World| !w.payable_routes(P1, hidden, "TURN_FACE_UP").is_empty();
    set(&mut w, hidden, json!([disguise]));
    assert!(!able(&w));
    set(&mut w, hidden, json!([disguise, less]));
    assert!(able(&w));
}

/// REQ-DSL-003. CR 303.4, 400.7f. What an Aura in the graveyard could enchant.
#[test]
fn req_dsl_003_hosts_of_an_aura_that_left() {
    let (mut w, source) = main_phase();
    let aura = put(&mut w, P1, ZoneKind::Graveyard, "Enchantment");
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let rock = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    face(&mut w, aura).subtypes = vec!["Aura".into()];
    set(
        &mut w,
        aura,
        json!([{"kind":"KEYWORD","abilityId":"test.enchant","keyword":"ENCHANT",
            "params":{"object":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}}]),
    );
    let test = json!({"pred":"COULD_BE_ENCHANTED_BY","ref":"SELF"});
    let mut ctx = super::environment::context(P1, source);
    assert!(!holds(&w, &ctx, bear, &test));
    ctx.bindings
        .insert(AURA_CARD.into(), vec![Referent::Object(aura)]);
    assert!(holds(&w, &ctx, bear, &test) && !holds(&w, &ctx, rock, &test));
}
