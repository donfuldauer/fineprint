// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The digital extension (docs/EXT-DIGITAL.md): boons, intensity, perpetual changes, random cards.
//! Also damage that stays, target names, the most common creature type and the ante (REQ-FMT-004).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::{left_out, world};
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceTarget};
use crate::interp::{EvalContext, InterpEnv, Referent};
use fineprint_dsl::ability::TargetSlotAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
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

fn power(w: &World, id: ObjectId) -> Option<i64> {
    InterpEnv::object(w, id).unwrap().power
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

fn of_zone(zone: &str) -> Value {
    json!({"zones":[zone],"pred":"OWNED_BY","player":me()})
}

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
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

fn digital(params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":params})
}

/// The main phase in the digital format.
fn digital_phase() -> (World, ObjectId) {
    let (mut w, source) = main_phase();
    w.format = Arc::new(crate::format::digital_1::preset());
    (w, source)
}

/// Whether `step` is left out for its definition, with a fault and without another change.
fn fails(w: &World, source: ObjectId, step: Value) -> bool {
    let ctx = super::environment::context(P1, source);
    left_out(&mut w.clone(), |w| {
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
    })
}

fn value(w: &World, source: ObjectId, v: Value) -> i64 {
    let ctx = super::environment::context(P1, source);
    let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
    crate::interp::eval_value(w, &ctx, &v).unwrap()
}

fn perpetual(objects: Value, change: Value) -> Value {
    let mut params = json!({"kind":"PERPETUAL","objects":objects,"power":0,"toughness":0});
    for (k, v) in change.as_object().unwrap() {
        params[k] = v.clone();
    }
    digital(params)
}

/// REQ-FMT-004. A boon can have several uses, a condition and another player.
#[test]
fn req_fmt_004_boons_with_uses_and_players() {
    let boon = json!({"op":"CREATE_DELAYED_TRIGGER","boon":true,"uses":3,
        "player":{"ref":"EACH_OPPONENT"},
        "interveningIf":{"pred":"COMPARE","cmp":"GE",
            "lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},"rhs":{"LITERAL":1}},
        "trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED","subject":me()}},
        "effect":[gain(json!({"LITERAL":1}))]});
    round_trip(&boon);
    let mut both = boon.clone();
    both["oneShot"] = json!(true);
    unreadable(both);
    let mut none = boon.clone();
    none["uses"] = json!(0);
    unreadable(none);
    let (mut w, source) = main_phase();
    run(&mut w, source, boon);
    assert_eq!(w.play.hooks.flow.delayed.boons(P2), 1);
    assert_eq!(value(&w, source, json!({"MEMORY":"controller.boons"})), 0);
}

/// REQ-FMT-004. Types, colors, sizes and costs change perpetually.
#[test]
fn req_fmt_004_perpetual_types_colors_and_sizes() {
    let (mut w, source) = digital_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let change = json!({"addCardTypes":["Artifact"],"setSubtypes":["Elf"],"colors":["U"],
        "basePower":{"LITERAL":4},"baseToughness":5,"manaCost":"{3}{U}"});
    run_as(&mut w, &named(bear)(source), perpetual(it(), change));
    live(&mut w);
    let view = InterpEnv::object(&w, bear).unwrap();
    let c = &view.characteristics;
    assert!(c.card_types.contains("Artifact") && c.card_types.contains("Creature"));
    assert!(c.subtypes.contains("Elf"));
    assert_eq!(c.colors, fineprint_dsl::card::ColorBitmask::BLUE);
    assert_eq!((view.power, view.toughness), (Some(4), Some(5)));
    assert_eq!(view.mana_value, 4);
    for bad in [json!({"colors":["blue"]}), json!({"addTypes":["Artifact"]})] {
        assert!(fails(&w, source, perpetual(json!({"ref":"SELF"}), bad)));
    }
}

/// REQ-FMT-004. CR 118.6. A perpetual keyword with the mana cost of the card as its cost.
#[test]
fn req_fmt_004_perpetual_keyword_for_the_mana_cost() {
    let (mut w, source) = digital_phase();
    let [priced, free] = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Graveyard, "Creature"));
    face(&mut w, priced).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{1}{B}").ok();
    let give = json!({"abilities":[{"kind":"KEYWORD","abilityId":"g","keyword":"UNEARTH",
        "params":{"costFromMana":true}}]});
    let has = |w: &mut World, id| {
        let abilities = face(w, id).abilities.clone();
        abilities.iter().any(|a| {
            let v = serde_json::to_value(a).unwrap();
            v["keyword"] == "UNEARTH" && v["params"]["cost"]["mana"] == "{1}{B}"
        })
    };
    for id in [priced, free] {
        run_as(&mut w, &named(id)(source), perpetual(it(), give.clone()));
    }
    assert!(has(&mut w, priced));
    assert!(face(&mut w, free).abilities.is_empty());
    let unknown = json!({"abilities":[{"kind":"KEYWORD","abilityId":"g","keyword":"NOTHING"}]});
    assert!(fails(&w, source, perpetual(json!({"ref":"SELF"}), unknown)));
}

/// REQ-FMT-004. CR 608.2. "This ability" is the one that resolves, also under a spell that was cast
/// meanwhile.
#[test]
fn req_fmt_004_this_ability_below_another_entry() {
    use crate::resolve::{EntryKind, ResolveState, SourceView, StackEntry, TargetCheck};
    let (mut w, source) = digital_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let lose = perpetual(json!({"ref":"SELF"}), json!({"loseThisAbility":true}));
    let ability = |id: &str, step: &Value| {
        json!([{"kind":"ACTIVATED","abilityId":id,"cost":[{"cost":"TAP_SOURCE"}],
            "effect":[step]}])
    };
    let plain = gain(json!({"LITERAL":1}));
    set(&mut w, source, ability("test.lost", &lose));
    set(&mut w, other, ability("test.kept", &plain));
    let entries = [(source, &lose), (other, &plain)].map(|(from, step)| StackEntry {
        id: w.ids.issue().unwrap(),
        source: Some(from),
        owner: P1,
        controller: P1,
        kind: EntryKind::Activated,
        targets: vec![],
        instructions: vec![op(step.clone())],
        has_intervening_if: false,
    });
    w.play.stack.extend(entries.iter().cloned());
    w.execute_instruction(
        &mut ChoiceContext::auto_default(),
        &entries[0],
        0,
        &TargetCheck::default(),
        SourceView::Current,
    )
    .unwrap();
    assert!(face(&mut w, source).abilities.is_empty());
    assert_eq!(face(&mut w, other).abilities.len(), 1);
    assert!(w.play.hooks.resolving.is_none());
}

/// REQ-ZONE-002. CR 406.3. A face-down movement can be followed, with the hidden cards bound.
#[test]
fn req_zone_002_following_a_face_down_movement() {
    let follow = json!({"op":"FOLLOW_MOVE","bind":"$gone","bindHidden":true,"body":[
        {"op":"MOVE","objects":it(),"toZone":"EXILE","faceDown":true},
        {"op":"FOR_EACH","iterator":{"ref":"BOUND","var":"$gone"},"bind":"$one",
            "body":[gain(json!({"LITERAL":1}))]}]});
    round_trip(&follow);
    let mut open = follow.clone();
    open.as_object_mut().unwrap().remove("bindHidden");
    unreadable(open);
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let physical = w.zones.object(card).unwrap().card;
    let before = w.game.player(P1).unwrap().life();
    run_as(&mut w, &named(card)(source), follow);
    let gone = w.zones.object_of_card(physical).unwrap();
    let gone = w.zones.object(gone).unwrap();
    assert!(gone.zone == ZoneId::Exile && gone.face_down);
    assert_eq!(w.game.player(P1).unwrap().life(), before + 1);
}

/// REQ-FMT-004. Without a printed amount the intensity starts at 0. A static ability reads it.
#[test]
fn req_fmt_004_intensity_starts_at_zero() {
    let (mut w, source) = digital_phase();
    let bonus = change(
        "7c",
        json!({"ref":"SELF"}),
        json!({"op":"MODIFY_PT","power":{"MEMORY":"intensity"},"toughness":0}),
    );
    set(&mut w, source, bonus);
    let before = power(&w, source).unwrap();
    assert_eq!(value(&w, source, json!({"MEMORY":"intensity"})), 0);
    let more = digital(json!({"kind":"INTENSIFY","group":"SELF","amount":{"LITERAL":3}}));
    run(&mut w, source, more);
    live(&mut w);
    assert_eq!(value(&w, source, json!({"MEMORY":"intensity"})), 3);
    assert_eq!(power(&w, source), Some(before + 3));
    let wrong = digital(json!({"kind":"INTENSIFY","group":"OTHER"}));
    assert!(fails(&w, source, wrong));
}

/// REQ-FMT-004. Random cards come from the registered ones that match.
#[test]
fn req_fmt_004_conjures_random_matching_cards() {
    let (mut w, source) = digital_phase();
    Arc::make_mut(&mut w.catalog).clear();
    for (key, kind) in [("test.beast", "Creature"), ("test.relic", "Artifact")] {
        let mut def = defs().remove(0);
        def.card_def_id = key.into();
        def.support_status = fineprint_dsl::card::SupportStatus::AutoParsed;
        let f = &mut def.faces[0];
        f.card_types = vec![kind.into()];
        f.abilities = vec![];
        if kind != "Creature" {
            f.subtypes = vec![];
            (f.power, f.toughness) = (None, None);
        }
        Arc::make_mut(&mut w.catalog).insert(key.into(), def.seal().unwrap());
    }
    let hand = |w: &World| w.zones.contents(ZoneId::Hand(P1));
    let before = hand(&w).len();
    let conjure = |filter: Value| {
        digital(json!({"kind":"CONJURE_RANDOM","objects":filter,"count":{"LITERAL":2}}))
    };
    run(&mut w, source, conjure(json!({"pred":"IS_CREATURE"})));
    let after = hand(&w);
    assert_eq!(after.len(), before + 2);
    for id in &after[before..] {
        let view = InterpEnv::object(&w, *id).unwrap();
        assert!(view.characteristics.card_types.contains("Creature"));
    }
    let zoned = json!({"zones":["LIBRARY"],"pred":"IS_CREATURE"});
    assert!(fails(&w, source, conjure(zoned)));
}

/// REQ-TURN-002. CR 514.2. A rule keeps the damage on some creatures.
#[test]
fn req_turn_002_damage_kept_in_the_cleanup_step() {
    let keep = rule(
        json!({"type":"RULE","kind":"DAMAGE_RULE","action":"KEEP_DAMAGE",
        "objects":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
            "player":{"ref":"EACH_OPPONENT"}}}),
    );
    assert!(!refused("Enchantment", keep.clone()));
    let mut wrong = keep.clone();
    wrong[0]["effects"][0]["amount"] = json!(1);
    assert!(refused("Enchantment", wrong));
    let (mut w, source) = main_phase();
    let [own, other] = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    set(&mut w, source, keep);
    for id in [own, other] {
        w.events.markers_mut().set_damage(id, 1);
    }
    let marked = |w: &World, id| {
        InterpEnv::object(w, id)
            .unwrap()
            .designations
            .contains("MARKED_DAMAGE")
    };
    assert!(marked(&w, own) && marked(&w, other));
    let kept = w.damage_kept();
    w.events.markers_mut().clear_damage_except(&kept);
    assert!(!marked(&w, own) && marked(&w, other));
}

/// REQ-CAST-002. CR 118.9, 202.3. An alternative cost of generic mana equal to the mana value.
#[test]
fn req_cast_002_alternative_cost_from_the_mana_value() {
    let grant = rule(
        json!({"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE",
        "costFromManaValue":true,"cost":[],"objects":of_zone("HAND")}),
    );
    let mut free = grant.clone();
    free[0]["effects"][0]["costFromManaValue"] = json!(false);
    assert!(!refused("Enchantment", grant.clone()));
    assert!(refused("Enchantment", free));
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    face(&mut w, card).mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{1}{U}{U}").ok();
    set(&mut w, source, grant);
    let given = serde_json::to_value(w.granted_alternatives(P1, card, 0)).unwrap();
    assert_eq!(given[0]["cost"][0]["mana"], json!("{3}"), "{given}");
    let castable = |w: &World| {
        w.priority_actions(P1).iter().any(|a| {
            matches!(a, ChoiceResponse::InitiateCast { object, cast_mode, .. }
                if *object == card && cast_mode == "ALTERNATIVE")
        })
    };
    assert!(!castable(&w));
    for _ in 0..3 {
        let mana = crate::mana::ManaUnit::new(crate::mana::ManaType::Colorless, source);
        crate::casting::PayState::mana_pool_mut(&mut w, P1).add(mana);
    }
    assert!(castable(&w));
}

/// REQ-DSL-003. CR 201.2b. Targets with different names.
#[test]
fn req_dsl_003_targets_with_different_names() {
    let slot: TargetSlotAST = serde_json::from_value(json!({"slot":0,"min":0,"max":2,
        "group":"DIFFERENT_NAMES","selector":mine()}))
    .unwrap();
    assert!(slot.distinct_groups());
    let (mut w, _) = main_phase();
    let ids = [0, 1, 2].map(|_| put(&mut w, P1, ZoneKind::Battlefield, "Creature"));
    for (id, name) in ids.iter().zip(["First", "Second", "First"]) {
        face(&mut w, *id).name = name.into();
    }
    live(&mut w);
    let groups = w.target_partitions(&slot, &ids.map(ChoiceTarget::Object));
    let sizes: Vec<_> = groups.iter().map(Vec::len).collect();
    assert_eq!(sizes, [2, 1]);
}

/// REQ-DSL-003. CR 205.3m. The creature type that the most cards of a set have.
#[test]
fn req_dsl_003_most_common_creature_type() {
    let library = of_zone("LIBRARY");
    let common = json!({"pred":"SHARES","attr":"CREATURE_TYPE","withAny":library,
        "mostCommon":true});
    let predicate: PredicateAST = serde_json::from_value(common.clone()).unwrap();
    assert_eq!(serde_json::to_value(&predicate).unwrap(), common);
    let mut wrong = common.clone();
    wrong["attr"] = json!("COLOR");
    assert!(serde_json::from_value::<PredicateAST>(wrong).is_err());
    let (mut w, source) = main_phase();
    let cards = w.zones.contents(ZoneId::Library(P1));
    assert!(cards.len() >= 3);
    for (n, id) in cards.iter().enumerate() {
        let f = face(&mut w, *id);
        f.card_types = vec!["Creature".into()];
        f.subtypes = vec![if n == 0 { "Elf" } else { "Goblin" }.into()];
    }
    live(&mut w);
    let ctx = super::environment::context(P1, source);
    let fits = |id| {
        let view = InterpEnv::object(&w, id).unwrap();
        crate::interp::eval_predicate_object(&w, &ctx, &predicate, &view).unwrap()
    };
    assert!(!fits(cards[0]) && fits(cards[1]));
    let step = json!({"op":"CHOOSE_FROM","choice":{"chooser":me(),"kind":"CREATURE_TYPE",
        "candidates":{"SELECTOR":library}},"bind":"$type",
        "body":[gain(json!({"LITERAL":1}))]});
    round_trip(&step);
}

/// REQ-ZONE-001. CR 407.2. An instruction antes a card only in a game with ante.
#[test]
fn req_zone_001_ante_by_an_instruction() {
    let ante = |zone: &str| json!({"op":"MOVE","objects":of_zone(zone),"toZone":"ANTE"});
    let spell = |step: Value| json!([{"kind":"SPELL","abilityId":"test.ante","effect":[step]}]);
    assert!(!refused("Sorcery", spell(ante("LIBRARY"))));
    assert!(refused("Sorcery", spell(ante("BATTLEFIELD"))));
    let (mut w, source) = main_phase();
    let count = |w: &World| w.zones.contents(ZoneId::Library(P1)).len();
    let before = count(&w);
    let mut plain = w.clone();
    run(&mut plain, source, ante("LIBRARY"));
    assert_eq!(
        (count(&plain), plain.play.ante.cards().count()),
        (before, 0)
    );
    let mut format = (*w.format).clone();
    format.ante = true;
    w.format = Arc::new(format);
    run(&mut w, source, ante("LIBRARY"));
    assert_eq!((count(&w), w.play.ante.cards().count()), (0, before));
}
