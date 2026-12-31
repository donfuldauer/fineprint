// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs that count targets or an amount, repeated costs, bans on what pays a cost, mana that isn't
//! lost, and cast permissions with counters or a condition (REQ-CAST-001, REQ-DSL-015). Synthetic
//! cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::EvalContext;
use crate::mana::{ManaType, ManaUnit};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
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

fn pay(q: &crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    })
}

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn add_mana(w: &mut World, kind: ManaType, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1).add(ManaUnit::new(kind, source));
    }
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

fn act(w: &World, action: ChoiceResponse) -> World {
    act_with(w, action, pay)
}

/// As [`act`], with the answers of `answer`.
fn act_with(
    w: &World,
    action: ChoiceResponse,
    answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut w = answered(
        w,
        move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
        answer,
    );
    live(&mut w);
    w
}

fn resolve(w: &mut World) {
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    live(w);
}

fn law(kind: &str, more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":kind,"players":me()});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    law
}

fn unreadable(v: Value) {
    assert!(
        serde_json::from_value::<Instruction>(v.clone()).is_err(),
        "{v}"
    );
}

fn markers(w: &World, id: ObjectId, kind: &str) -> i64 {
    w.events.markers().counter(id, kind)
}

fn add_counters(w: &mut World, id: ObjectId, kind: &str, n: i64) {
    run(
        w,
        id,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,"count":{"LITERAL":n}}),
    );
}

/// REQ-CAST-001. CR 702.24a. Cumulative upkeep costs its price once for each age counter.
#[test]
fn req_cast_001_cost_paid_once_for_each_counter() {
    let (mut w, source) = main_phase();
    let step = json!({"op":"UNLESS","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}],
        "payer":me(),"costTimes":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"age"}}},
        "body":[{"op":"SACRIFICE","player":me(),"selector":{"ref":"SELF"},
            "count":{"LITERAL":1}}]});
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    add_counters(&mut w, source, "age", 3);
    let before = life(&w, P1);
    let ctx = super::environment::context(P1, source);
    let instruction = op(step);
    let w = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &instruction),
        |q| {
            let yes = ChoiceResponse::Yes;
            pay(q).or_else(|| q.validate(&yes).is_ok().then_some(yes))
        },
    );
    assert_eq!(life(&w, P1), before - 6);
    assert!(w.permanents.get(source).is_some());
}

/// REQ-ING-008. A repeated cost has no fixed first payer.
#[test]
fn req_ing_008_malformed_repeated_costs() {
    unreadable(
        json!({"op":"UNLESS","cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":2}}],
        "payer":me(),"costTimes":"MANY","body":[]}),
    );
    unreadable(json!({"cost":"UNTAP_OBJECTS","selector":{"ref":"SELF"}}));
}

/// REQ-CAST-001. CR 701.26b. Tapped permanents are untapped as a cost.
#[test]
fn req_cast_001_untapping_permanents_as_a_cost() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let ability = json!([{"kind":"ACTIVATED","abilityId":"test.use","cost":[
        {"cost":"UNTAP_OBJECTS","count":{"LITERAL":1},"selector":{"zones":["BATTLEFIELD"],
            "op":"AND","conditions":[{"pred":"IS_CREATURE"},
                {"pred":"CONTROLLED_BY","player":me()}]}}],
        "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}]);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    // The permanent of the shared world starts tapped.
    w.permanents.set_tapped(source, false).unwrap();
    let use_it = ChoiceResponse::Activate {
        object: source,
        ability_id: "test.use".into(),
    };
    assert!(
        !w.priority_actions(P1).contains(&use_it),
        "nothing is tapped"
    );
    w.execute_one(GameEvent::Tap { object: other }).unwrap();
    assert!(w.priority_actions(P1).contains(&use_it));
    let w = act(&w, use_it);
    assert!(!w.permanents.get(other).unwrap().status().tapped);
    assert_eq!(w.play.stack.len(), 1);
}

/// REQ-CAST-001. CR 601.2f. Spells cost less or more for each of their targets.
#[test]
fn req_cast_001_cost_changes_for_each_target() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    cost(&mut w, card, "{2}{G}");
    face(&mut w, card).abilities = serde_json::from_value(json!([{"kind":"SPELL",
        "abilityId":"test.spell","targets":[{"slot":0,"min":1,"max":1,
            "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
        "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}]))
    .unwrap();
    live(&mut w);
    add_mana(&mut w, ManaType::Green, 2);
    assert!(!offers(&w, card, "NORMAL"));
    let less = rule(law(
        "COST_REDUCTION",
        json!({"genericAmount":{"LITERAL":1},"perTarget":true}),
    ));
    assert!(!refused("Creature", less.clone()));
    set(&mut w, source, less);
    assert!(offers(&w, card, "NORMAL"), "one target takes {{1}} off");
    assert_eq!(act(&w, cast_of(card, 0, "NORMAL")).play.stack.len(), 1);
    set(
        &mut w,
        source,
        rule(law(
            "COST_INCREASE",
            json!({"cost":[{"cost":"PAY_MANA","mana":"{1}"}],"perTarget":true}),
        )),
    );
    add_mana(&mut w, ManaType::Green, 1);
    assert!(!offers(&w, card, "NORMAL"), "it costs {{3}}{{G}}");
    add_mana(&mut w, ManaType::Green, 1);
    assert!(offers(&w, card, "NORMAL"));
}

/// REQ-CAST-001. CR 601.2f. A price of colored mana, once for each of a number of objects.
#[test]
fn req_cast_001_colored_price_that_counts() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{G}");
    let more = rule(law(
        "COST_INCREASE",
        json!({"cost":[{"cost":"PAY_MANA","mana":"{B}"}],
            "times":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"charge"}}}}),
    ));
    assert!(!refused("Creature", more.clone()));
    set(&mut w, source, more);
    add_mana(&mut w, ManaType::Green, 1);
    assert!(offers(&w, card, "NORMAL"), "no counters, no change");
    add_counters(&mut w, source, "charge", 2);
    live(&mut w);
    add_mana(&mut w, ManaType::Black, 1);
    assert!(!offers(&w, card, "NORMAL"));
    add_mana(&mut w, ManaType::Black, 1);
    assert!(offers(&w, card, "NORMAL"));
}

/// REQ-CAST-001. CR 601.2f. Changes for spells from certain zones or for one way to cast.
#[test]
fn req_cast_001_cost_changes_by_origin_and_keyword() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Sorcery");
    cost(&mut w, card, "{4}{G}");
    face(&mut w, card).abilities = serde_json::from_value(json!([
        {"kind":"KEYWORD","abilityId":"test.flashback","keyword":"FLASHBACK",
            "params":{"cost":[{"cost":"PAY_MANA","mana":"{1}{G}"}]}}]))
    .unwrap();
    live(&mut w);
    add_mana(&mut w, ManaType::Green, 2);
    assert!(offers(&w, card, "FLASHBACK"));
    let amount = json!({"LITERAL":1});
    set(
        &mut w,
        source,
        rule(law(
            "COST_INCREASE",
            json!({"costKeyword":"FLASHBACK","genericAmount":amount}),
        )),
    );
    assert!(!offers(&w, card, "FLASHBACK"));
    set(
        &mut w,
        source,
        rule(law(
            "COST_INCREASE",
            json!({"castFrom":["YOUR_GRAVEYARD","EXILE"],"genericAmount":amount}),
        )),
    );
    assert!(!offers(&w, card, "FLASHBACK"));
    set(
        &mut w,
        source,
        rule(law(
            "COST_INCREASE",
            json!({"castFrom":"EXILE","genericAmount":amount}),
        )),
    );
    assert!(offers(&w, card, "FLASHBACK"));
}

/// REQ-CAST-001. CR 101.2, 118.3. Life and permanents that can't pay for spells or abilities.
#[test]
fn req_cast_001_ban_on_what_pays_a_cost() {
    let (mut w, source) = main_phase();
    let holder = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let ability = |cost: Value| {
        json!([{"kind":"ACTIVATED","abilityId":"test.use","cost":[cost],
            "effect":[{"op":"DRAW","player":me(),"count":{"LITERAL":1}}]}])
    };
    let use_it = ChoiceResponse::Activate {
        object: source,
        ability_id: "test.use".into(),
    };
    for (cost, action) in [
        (
            json!({"cost":"PAY_LIFE","amount":{"LITERAL":1}}),
            "PAY_LIFE",
        ),
        (
            json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}),
            "SACRIFICE",
        ),
    ] {
        set(&mut w, holder, json!([]));
        set(&mut w, source, ability(cost));
        assert!(w.priority_actions(P1).contains(&use_it), "{action}");
        let mut ban = json!({"type":"RULE","kind":"PROHIBITION","action":action,
            "causes":"COSTS","players":everyone()});
        if action == "SACRIFICE" {
            ban["objects"] = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
        }
        assert!(!refused("Artifact", rule(ban.clone())), "{action}");
        set(&mut w, holder, rule(ban));
        assert!(!w.priority_actions(P1).contains(&use_it), "{action}");
    }
}

/// REQ-CAST-001. CR 106.4, 500.5. Mana that would be lost becomes colorless instead.
#[test]
fn req_cast_001_lost_mana_becomes_colorless() {
    let (mut w, source) = main_phase();
    let rules = |mana: &str| {
        rule(law(
            "MANA_RULE",
            json!({"action":"LOST_BECOMES","mana":mana}),
        ))
    };
    assert!(!refused("Creature", rules("{C}")));
    assert!(refused("Creature", rules("{1}")));
    set(&mut w, source, rules("{C}"));
    add_mana(&mut w, ManaType::Red, 2);
    crate::turn::TurnHost::empty_mana_pools(&mut w).unwrap();
    let kinds: Vec<_> = w
        .mana_pool_mut(P1)
        .empty()
        .into_iter()
        .map(|unit| unit.mana_type)
        .collect();
    assert_eq!(kinds, [ManaType::Colorless; 2]);
}

/// REQ-CAST-001. CR 609.4b. Mana of any color for the abilities of certain permanents only.
#[test]
fn req_cast_001_any_color_for_the_abilities_of_some_permanents() {
    let (mut w, source) = main_phase();
    let holder = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let spend = |kind: &str| {
        rule(law(
            "MANA_RULE",
            json!({"action":"SPEND_AS","as":"ANY_COLOR",
                "sources":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":kind}}}),
        ))
    };
    set(
        &mut w,
        source,
        json!([{"kind":"ACTIVATED","abilityId":"test.use",
            "cost":[{"cost":"PAY_MANA","mana":"{G}"}],
            "effect":[{"op":"DRAW","player":me(),"count":{"LITERAL":1}}]}]),
    );
    add_mana(&mut w, ManaType::Red, 1);
    let use_it = ChoiceResponse::Activate {
        object: source,
        ability_id: "test.use".into(),
    };
    set(&mut w, holder, spend("Artifact"));
    assert!(!w.priority_actions(P1).contains(&use_it));
    set(&mut w, holder, spend("Creature"));
    assert!(w.priority_actions(P1).contains(&use_it));
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{G}");
    assert!(!offers(&w, card, "NORMAL"), "a spell isn't an ability");
}

/// REQ-CAST-001. CR 601.3, 614.1c. A cast permission with counters and with mana of any type.
#[test]
fn req_cast_001_permission_with_counters_and_any_mana() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    cost(&mut w, card, "{G}");
    let allow = |more: Value| {
        let mut allow = law(
            "CAST_PERMISSION",
            json!({"action":"CAST","zone":"GRAVEYARD",
                "objects":{"zones":["STACK"],"pred":"IS_CREATURE"}}),
        );
        for (key, value) in more.as_object().unwrap() {
            allow[key] = value.clone();
        }
        rule(allow)
    };
    let with = json!({"entryCounters":{"finality":{"LITERAL":1}},"spendAs":"ANY_TYPE"});
    assert!(!refused("Creature", allow(with.clone())));
    assert!(refused(
        "Creature",
        allow(json!({"entryCounters":{"finality":0}}))
    ));
    assert!(refused("Creature", allow(json!({"spendAs":"RED"}))));
    set(&mut w, source, allow(json!({})));
    add_mana(&mut w, ManaType::Colorless, 1);
    assert!(!offers(&w, card, "NORMAL"));
    set(&mut w, source, allow(with));
    assert!(offers(&w, card, "NORMAL"));
    let known = w.permanents.ids();
    let mut w = act(&w, cast_of(card, 0, "NORMAL"));
    resolve(&mut w);
    let mut ids = w.permanents.ids();
    ids.retain(|id| !known.contains(id));
    assert_eq!(ids.len(), 1);
    assert_eq!(markers(&w, ids[0], "finality"), 1);
}

/// REQ-CAST-001. CR 101.2, 707.10. A spell that can't be copied.
#[test]
fn req_cast_001_spell_that_cant_be_copied() {
    use crate::casting::CopyState;
    let (mut w, _) = main_phase();
    let ban = |more: Value| {
        let mut ban = json!({"type":"RULE","kind":"PROHIBITION","action":"COPY",
            "objects":{"ref":"SELF"}});
        for (key, value) in more.as_object().unwrap() {
            ban[key] = value.clone();
        }
        json!([{"kind":"STATIC","abilityId":"test.ban","functionsIn":["STACK"],"effects":[ban]}])
    };
    assert!(!refused("Sorcery", ban(json!({}))));
    assert!(refused("Sorcery", ban(json!({"players":everyone()}))));
    let card = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    cost(&mut w, card, "{0}");
    let plain = act(&w, cast_of(card, 0, "NORMAL"));
    assert!(plain.can_be_copied(plain.play.stack[0].id));
    face(&mut w, card).abilities = serde_json::from_value(ban(json!({}))).unwrap();
    live(&mut w);
    let banned = act(&w, cast_of(card, 0, "NORMAL"));
    assert!(!banned.can_be_copied(banned.play.stack[0].id));
}

/// REQ-CAST-001. CR 601.3. A play permission that holds only while its condition does.
#[test]
fn req_cast_001_permission_with_a_condition() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    cost(&mut w, card, "{0}");
    let step = json!({"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"],
        "pred":"IS_CREATURE"},"duration":{"kind":"UNTIL_END_OF_TURN"},"who":me(),
        "onlyIf":{"pred":"COMPARE","cmp":"GE",
            "lhs":{"MEMORY":"controller.attackedWith.wolf"},"rhs":{"LITERAL":1}}});
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    unreadable(
        json!({"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"]},
        "duration":{"kind":"UNTIL_END_OF_TURN"},"who":me(),"onlyIf":true}),
    );
    run(&mut w, source, step);
    live(&mut w);
    assert!(!offers(&w, card, "NORMAL"));
    face(&mut w, source).subtypes = vec!["Wolf".into()];
    live(&mut w);
    w.play.attack_history.insert((source, P1, Some(P2)));
    assert!(offers(&w, card, "NORMAL"));
}

/// REQ-DSL-014. CR 118.6, 702.35a. Keywords given with a cost equal to the card's mana cost.
#[test]
fn req_dsl_014_granted_cost_equal_to_the_mana_cost() {
    let (mut w, source) = main_phase();
    let give = |zone: &str, keyword: &str, params: Value| {
        json!([{"kind":"STATIC","abilityId":"test.give","effects":[{"type":"CHAR","layer":"6",
            "affected":{"zones":[zone],"op":"AND","conditions":[
                {"pred":"IS_CREATURE"},{"pred":"OWNED_BY","player":me()}]},
            "modification":{"op":"ADD_KEYWORD","keyword":keyword,"params":params}}]}])
    };
    let own = json!({"costFromMana":true});
    let less = json!({"costFromMana":true,"reduceGeneric":2});
    for (zone, keyword) in [
        ("HAND", "BLITZ"),
        ("HAND", "FORETELL"),
        ("HAND", "MADNESS"),
        ("HAND", "MIRACLE"),
        ("GRAVEYARD", "EMBALM"),
        ("GRAVEYARD", "ENCORE"),
        ("GRAVEYARD", "ETERNALIZE"),
        ("GRAVEYARD", "HARMONIZE"),
        ("GRAVEYARD", "UNEARTH"),
    ] {
        for params in [&own, &less] {
            assert!(
                !refused("Creature", give(zone, keyword, params.clone())),
                "{keyword}"
            );
        }
    }
    assert!(refused(
        "Creature",
        give("HAND", "MADNESS", json!({"costFromMana":false}))
    ));
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let without = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{1}{G}");
    set(&mut w, source, give("HAND", "MADNESS", own));
    let given = w.granted_keywords(card, &["MADNESS"]);
    let given = serde_json::to_value(&given).unwrap();
    assert_eq!(given[0]["params"]["cost"][0]["mana"], "{1}{G}");
    assert!(w.granted_keywords(without, &["MADNESS"]).is_empty());
}
