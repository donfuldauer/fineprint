// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs, prohibitions, choices and mana that few cards ask for (REQ-DSL-015). Synthetic cards
//! only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceSession, ChoiceTarget, PendingChoiceRequest, Status};
use crate::effects::{EffectHost, Prohibited};
use crate::interp::{ChosenValue, EvalContext, InterpEnv, Referent};
use crate::mana::{ManaType, ManaUnit};
use crate::permanent::AttachTarget;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn refused(v: Value) {
    assert!(
        serde_json::from_value::<Instruction>(v.clone()).is_err(),
        "{v}"
    );
}

fn face(w: &mut World, id: ObjectId) -> &mut fineprint_dsl::card::CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    face(w, id).abilities = serde_json::from_value(abilities).unwrap();
}

fn live(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

/// A world in the first main phase of P1's turn, and P1's permanent.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(3, 1);
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    live(&mut w);
    (w, source)
}

/// A new object with the first synthetic definition, a creature.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    Arc::make_mut(&mut w.defs).insert(card, defs().remove(0));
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
    id
}

fn run_as(w: &mut World, ctx: &EvalContext, step: Value) {
    w.instruction(&mut ChoiceContext::auto_default(), ctx, &op(step))
        .unwrap();
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    run_as(w, &super::environment::context(P1, source), step);
}

/// Runs a step and answers each question with `answer`, or with its default.
fn play(
    w: &World,
    ctx: &EvalContext,
    step: Value,
    answer: impl Fn(&PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let (ctx, step) = (ctx.clone(), op(step));
    let run = move |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    while let Some(q) = session.pending().cloned() {
        let response = answer(&q).unwrap_or(q.default_on_timeout);
        session.submit(q.request_id, response).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    state.clone()
}

fn pay(_: &PendingChoiceRequest) -> Option<ChoiceResponse> {
    Some(ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    })
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn add_mana(w: &mut World, kind: ManaType, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1).add(ManaUnit::new(kind, source));
    }
}

/// Another permanent of P1 that `{T}` turns into mana.
fn tapper(w: &mut World, params: Value) -> ObjectId {
    let id = put(w, P1, ZoneKind::Battlefield);
    let f = face(w, id);
    f.card_types = vec!["Land".into()];
    f.subtypes = vec!["Island".into()];
    f.mana_cost = None;
    (f.power, f.toughness) = (None, None);
    set(
        w,
        id,
        json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT",
                "id":"native.mana.add","version":1,"params":params}]}]),
    );
    live(w);
    id
}

fn mine() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}})
}

fn rule(rule: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.rule","effects":[rule]}])
}

/// REQ-DSL-003. CR 106.3. The mana from sources of one quality that was spent on a spell.
#[test]
fn req_dsl_003_mana_spent_by_quality_of_its_source() {
    let (mut w, source) = main_phase();
    let mut history = crate::memory::SpellHistory {
        costs_paid: vec!["manaFrom.treasure".into(), "manaFrom.treasure".into()],
        ..Default::default()
    };
    history.mana_spent.insert(("red".into(), "snow".into()), 1);
    w.memories
        .get_mut_or_default(source)
        .set_spell_history(history);
    let spent = |quality: &str| {
        let v = json!({"HISTORY":{"MANA_SPENT_TO_CAST":{"ref":"SELF","source":quality}}});
        let v: ValueExpressionAST = serde_json::from_value(v).unwrap();
        crate::interp::eval_value(&w, &super::environment::context(P1, source), &v).unwrap()
    };
    assert_eq!((spent("treasure"), spent("cave"), spent("snow")), (2, 0, 1));
    for bad in [
        json!({"ref":"SELF","source":"golden"}),
        json!({"ref":"SELF","source":"snow","color":{"name":"red"}}),
    ] {
        let v = json!({"HISTORY":{"MANA_SPENT_TO_CAST":bad}});
        assert!(serde_json::from_value::<ValueExpressionAST>(v).is_err());
    }
}

/// REQ-DSL-010. CR 118.12, 202.1. The mana cost of an object as the price of an effect.
#[test]
fn req_dsl_010_price_is_the_mana_cost_of_an_object() {
    let (mut w, source) = main_phase();
    face(&mut w, source).mana_cost = ManaCostDSL::parse("{2}").ok();
    live(&mut w);
    let step = json!({"op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":[],
        "manaCostOf":{"ref":"SELF"},
        "body":[{"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}]});
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    let ctx = super::environment::context(P1, source);
    assert_eq!(life(&play(&w, &ctx, step.clone(), |_| None), P1), 17);
    add_mana(&mut w, ManaType::Colorless, 2);
    let paid = play(&w, &ctx, step.clone(), pay);
    assert_eq!((life(&paid, P1), paid.mana_pool(P1).len()), (20, 0));
    // CR 118.6. No mana cost can't be paid.
    face(&mut w, source).mana_cost = None;
    live(&mut w);
    assert_eq!(life(&play(&w, &ctx, step.clone(), |_| None), P1), 17);
    let mut bad = step;
    bad["costX"] = json!({"LITERAL":1});
    refused(bad);
}

/// REQ-CAST-001. CR 119.7. Life that other players gain can be a cost.
#[test]
fn req_cast_001_players_gain_life_as_a_cost() {
    let (mut w, source) = main_phase();
    let cost = json!({"cost":"PLAYERS_GAIN_LIFE","players":{"ref":"EACH_OPPONENT"},
        "amount":{"LITERAL":3}});
    let item = serde_json::from_value(cost).unwrap();
    let pay = |w: &mut World| {
        w.pay_cost_item_with_choices(&mut ChoiceContext::auto_default(), P1, source, &item)
            .unwrap()
            .is_ok()
    };
    assert!(pay(&mut w));
    assert_eq!((life(&w, P1), life(&w, P2)), (20, 23));
}

/// REQ-CAST-001, REQ-LAYER-003. CR 118.9, 602.2b. A price for the first activation of a keyword
/// each turn is offered beside the printed cost, once.
#[test]
fn req_cast_001_first_activation_of_a_kind_has_another_price() {
    let (mut w, gear) = main_phase();
    let f = face(&mut w, gear);
    f.card_types = vec!["Artifact".into()];
    f.subtypes = vec!["Equipment".into()];
    (f.power, f.toughness) = (None, None);
    let holder = put(&mut w, P1, ZoneKind::Battlefield);
    let price = json!({"type":"RULE","kind":"COST_SET","activationOnly":true,"optional":true,
        "activationKeyword":"EQUIP","activationOrdinal":1,"players":{"ref":"CONTROLLER"},
        "cost":[{"cost":"PAY_MANA","mana":"{0}"}]});
    set(&mut w, holder, rule(price));
    set(
        &mut w,
        gear,
        json!([{"kind":"KEYWORD","abilityId":"equip","keyword":"EQUIP",
            "params":{"cost":[{"cost":"PAY_MANA","mana":"{3}"}]}}]),
    );
    live(&mut w);
    let action = ChoiceResponse::Activate {
        object: gear,
        ability_id: "equip.k0".into(),
    };
    assert!(w.priority_actions(P1).contains(&action));
    let act = action.clone();
    let mut session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.try_take_action(P1, &act, c).map(|_| ())
    })
    .unwrap();
    while let Some(q) = session.pending().cloned() {
        let mut answer = q.default_on_timeout;
        match &mut answer {
            ChoiceResponse::ConfigureCosts { alternative, .. } => *alternative = Some(1),
            ChoiceResponse::SelectTargets { targets } => {
                *targets = vec![vec![ChoiceTarget::Object(holder)]];
            }
            _ => {}
        }
        session.submit(q.request_id, answer).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    let mut w = state.clone();
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(w.play.kind_uses.get(&(P1, "EQUIP".to_owned())), Some(&1));
    w.play.stack.clear();
    assert!(!w.priority_actions(P1).contains(&action));
}

/// REQ-CAST-004. CR 605.1b, 605.4a. Additional mana can be counted, and its trigger can do more.
#[test]
fn req_cast_004_counted_additional_mana_and_its_sequel() {
    let (mut w, source) = main_phase();
    let trigger = |params: Value, tail: Value| {
        let mut effect = vec![
            json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":params}),
        ];
        effect.extend(tail.as_array().unwrap().iter().cloned());
        json!([{"kind":"TRIGGERED","abilityId":"test.more","isManaAbility":true,
            "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":mine(),
                "filters":{"tappedForMana":true}}},"effect":effect}])
    };
    let counted = json!({"mana":"{G}","player":{"ref":"THAT_PLAYER"},"amount":{"COUNT":mine()}});
    let sting = json!([{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
        "recipients":{"ref":"THAT_PLAYER"},"amount":{"LITERAL":1}}]);
    set(&mut w, source, trigger(counted.clone(), sting));
    let land = tapper(&mut w, json!({"mana":"{U}","player":{"ref":"CONTROLLER"}}));
    w.activate_mana_ability(P1, land, "test.tap").unwrap();
    assert_eq!(w.mana_pool(P1).count(ManaType::Green), 2);
    assert_eq!((w.mana_pool(P1).len(), life(&w, P1)), (3, 19));
    let supported = |v: Value| {
        let AbilityAST::Triggered(a) = serde_json::from_value::<Vec<AbilityAST>>(v)
            .unwrap()
            .remove(0)
        else {
            panic!("a trigger");
        };
        World::supports_mana_trigger(&a)
    };
    assert!(supported(trigger(counted.clone(), json!([]))));
    let draw = json!([{"op":"DRAW","player":{"ref":"THAT_PLAYER"},"count":{"LITERAL":1}}]);
    assert!(!supported(trigger(counted, draw)));
}

/// REQ-CAST-004. CR 106.6. Mana for costs with {X}, and mana that no spell can be cast with.
#[test]
fn req_cast_004_mana_for_x_costs_or_no_spells() {
    let (mut w, source) = main_phase();
    let spell = w.zones.contents(ZoneId::Hand(P1))[0];
    for (cost, has_x) in [("{X}{G}", true), ("{G}", false)] {
        face(&mut w, spell).mana_cost = ManaCostDSL::parse(cost).ok();
        let purpose = PayState::purpose(&w, P1, spell);
        assert_eq!(purpose.tags.contains("cost:has-x"), has_x);
        let restriction = |params: Value| {
            let call = json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                "params":params});
            let Instruction::NativeEffect(call) = op(call) else {
                panic!("a call");
            };
            World::mana_restriction(&call, false)
        };
        let only = restriction(json!({"mana":"{C}","spendOnly":"cost:has-x"}));
        assert_eq!(only.unwrap().unwrap().allows(&purpose), has_x);
        let foretell = json!({"mana":"{C}","spendOnly":["special:foretell","spell:instant"]});
        assert!(restriction(foretell).is_ok());
        let none = restriction(json!({"mana":"{C}","exceptSpells":true}));
        let none = none.unwrap().unwrap();
        assert!(!none.allows(&purpose));
        assert!(none.allows(&PayState::purpose(&w, P1, source)));
        let both = json!({"mana":"{C}","exceptSpells":true,"spendOnly":"ability"});
        assert!(restriction(both).is_err());
    }
}

/// REQ-DSL-003, REQ-LAYER-003. CR 106.4, 613.4c. Power that counts unspent mana follows the pool.
#[test]
fn req_dsl_003_unspent_mana_as_a_number() {
    let (mut w, source) = main_phase();
    let amount = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"UNSPENT_MANA":"U"}}});
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.grow","effects":[{"type":"CHAR","layer":"7c",
            "affected":{"ref":"SELF"},
            "modification":{"op":"MODIFY_PT","power":amount,"toughness":{"LITERAL":0}}}]}]),
    );
    let land = tapper(
        &mut w,
        json!({"mana":"{U}{C}","player":{"ref":"CONTROLLER"}}),
    );
    let power = |w: &World| InterpEnv::object(w, source).unwrap().power.unwrap();
    let before = power(&w);
    w.activate_mana_ability(P1, land, "test.tap").unwrap();
    assert_eq!(power(&w), before + 1);
    assert_eq!((w.unspent_mana(P1, None), w.unspent_mana(P2, None)), (2, 0));
    crate::turn::TurnHost::empty_mana_pools(&mut w).unwrap();
    assert_eq!(power(&w), before);
    let bad = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"UNSPENT_MANA":"Z"}}});
    assert!(serde_json::from_value::<ValueExpressionAST>(bad).is_err());
}

/// REQ-LAYER-003. CR 101.2. What an opponent controls can't make a player sacrifice or discard.
#[test]
fn req_layer_003_no_sacrifice_or_discard_because_of_opponents() {
    let (mut w, source) = main_phase();
    let ban = |action: &str| {
        json!({"type":"RULE","kind":"PROHIBITION","action":action,"causes":"OPPONENTS",
            "players":{"ref":"CONTROLLER"}})
    };
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.ban",
            "effects":[ban("SACRIFICE"),ban("DISCARD")]}]),
    );
    live(&mut w);
    let theirs = put(&mut w, P2, ZoneKind::Battlefield);
    let all = json!({"players":"ALL_PLAYERS"});
    let steps = [
        json!({"op":"DISCARD","player":all,"count":{"LITERAL":1}}),
        json!({"op":"SACRIFICE","player":all,"count":{"LITERAL":1},
            "selector":{"zones":["BATTLEFIELD"],"pred":"IS_PERMANENT"}}),
    ];
    for (player, by, kept) in [(P2, theirs, true), (P1, source, false)] {
        let mut w = w.clone();
        let ctx = super::environment::context(player, by);
        for step in &steps {
            run_as(&mut w, &ctx, step.clone());
        }
        assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), usize::from(kept));
        assert_eq!(w.permanents.get(source).is_some(), kept);
        assert!(w.permanents.get(theirs).is_none());
    }
    let mut bad = ban("DRAW");
    let why = |v: &Value| super::silent_shapes::silent(&rule(v.clone())[0], true);
    assert!(why(&bad).is_some());
    bad["action"] = json!("DISCARD");
    assert!(why(&bad).is_none());
    bad["causes"] = json!("NOBODY");
    assert!(why(&bad).is_some());
}

/// REQ-LAYER-003. CR 101.2, 701.23. Players can't search because of what they control themselves.
#[test]
fn req_layer_003_no_search_by_own_effects() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        rule(
            json!({"type":"RULE","kind":"PROHIBITION","action":"SEARCH_LIBRARY",
            "causes":"CONTROLLER","players":{"players":"ALL_PLAYERS"}}),
        ),
    );
    live(&mut w);
    for (cause, stopped) in [(P1, true), (P2, false)] {
        w.play.hooks.current = Some(super::environment::context(cause, source));
        assert_eq!(EffectHost::cant_search(&w, P1), stopped);
    }
    assert!(!w.prohibited(&Prohibited::Discard(P1)));
}

/// REQ-LAYER-003. CR 201.4, 611.2c. A rule that lasts keeps the word chosen as it was made.
#[test]
fn req_layer_003_chosen_name_in_a_lasting_rule() {
    let (mut w, source) = main_phase();
    let mut ctx = super::environment::context(P1, source);
    ctx.chosen
        .insert("$name".into(), ChosenValue::Word("Test Oak".into()));
    let mut rule =
        serde_json::from_value(json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
        "players":{"ref":"EACH_OPPONENT"},
        "objects":{"zones":["STACK"],"pred":"HAS_NAME","value":{"chosen":"$name"}}}))
        .unwrap();
    w.bind_rule_references(&ctx, &mut rule);
    assert_eq!(rule.params["objects"]["value"], json!({"name":"Test Oak"}));
    live(&mut w);
}

/// REQ-SBA-001. CR 702.16b, 702.16c. A player's protection from a quality lets other Auras stay.
#[test]
fn req_sba_001_player_protection_from_a_quality() {
    let (mut w, source) = main_phase();
    let [red, other] = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Battlefield));
    face(&mut w, red).card_types = vec!["Enchantment".into()];
    set(
        &mut w,
        source,
        rule(json!({"type":"RULE","kind":"SBA_RULE","rule":"PROTECTION",
            "player":{"ref":"CONTROLLER"},"attachments":{"zones":["BATTLEFIELD"],
                "pred":"HAS_CARD_TYPE","value":{"name":"Enchantment"}}})),
    );
    live(&mut w);
    assert!(!w.attachment_rules_allow(red, AttachTarget::Player(P1)));
    assert!(w.attachment_rules_allow(red, AttachTarget::Player(P2)));
    assert!(w.attachment_rules_allow(other, AttachTarget::Player(P1)));
}

/// REQ-CAST-001. CR 601.3. A spell that is cast early only for some targets needs one of them.
#[test]
fn req_cast_001_early_cast_depends_on_the_target() {
    let (mut w, bear) = main_phase();
    let relic = put(&mut w, P1, ZoneKind::Battlefield);
    face(&mut w, relic).card_types = vec!["Artifact".into(), "Creature".into()];
    let spell = w.zones.contents(ZoneId::Hand(P1))[0];
    let f = face(&mut w, spell);
    f.card_types = vec!["Sorcery".into()];
    f.subtypes.clear();
    f.mana_cost = ManaCostDSL::parse("{0}").ok();
    (f.power, f.toughness) = (None, None);
    let artifact = json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE",
        "value":{"name":"Artifact"}});
    set(
        &mut w,
        spell,
        json!([{"kind":"SPELL","abilityId":"test.spell",
            "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],
                "pred":"IS_CREATURE"}}],
            "effect":[{"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"TARGET","slot":0}}]},
        {"kind":"STATIC","abilityId":"test.early","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST","timing":"INSTANT",
                "objects":{"ref":"SELF"},"player":{"ref":"CONTROLLER"},
                "ifTargetMatches":artifact}]}]),
    );
    w.game.set_active_player(Some(P2)).unwrap();
    live(&mut w);
    let action = ChoiceResponse::InitiateCast {
        object: spell,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    assert!(w.priority_actions(P1).contains(&action));
    for (target, works) in [(relic, true), (bear, false)] {
        let act = action.clone();
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.try_take_action(P1, &act, c).map(|_| ())
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        while let Some(q) = session.pending().cloned() {
            let mut answer = q.default_on_timeout;
            if let ChoiceResponse::SelectTargets { targets } = &mut answer {
                *targets = vec![vec![ChoiceTarget::Object(target)]];
            }
            session.submit(q.request_id, answer).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished");
        };
        assert_eq!(state.play.stack.len(), usize::from(works));
    }
    face(&mut w, relic).card_types = vec!["Creature".into()];
    live(&mut w);
    assert!(!w.priority_actions(P1).contains(&action));
}

/// REQ-ACT-001. CR 506.1, 602.5. Abilities that can't be activated during combat, except for mana.
#[test]
fn req_act_001_no_activations_during_combat() {
    let (mut w, source) = main_phase();
    let user = put(&mut w, P1, ZoneKind::Battlefield);
    set(
        &mut w,
        user,
        json!([{"kind":"ACTIVATED","abilityId":"test.gain","cost":[{"cost":"PAY_MANA","mana":"{0}"}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]}]),
    );
    set(
        &mut w,
        source,
        rule(
            json!({"type":"RULE","kind":"PROHIBITION","action":"ACTIVATE",
            "exceptManaAbilities":true,"duringCombat":true,
            "players":{"players":"ALL_PLAYERS"}}),
        ),
    );
    live(&mut w);
    let action = ChoiceResponse::Activate {
        object: user,
        ability_id: "test.gain".into(),
    };
    assert!(w.priority_actions(P1).contains(&action));
    w.begin_phase(Phase::Combat).unwrap();
    live(&mut w);
    assert!(!w.priority_actions(P1).contains(&action));
}

/// REQ-EVENT-001. CR 122.1, 614.12. A permanent can enter with counters and fear.
#[test]
fn req_event_001_enters_with_fear() {
    let (mut w, _) = main_phase();
    let card = w.zones.contents(ZoneId::Hand(P1))[0];
    set(
        &mut w,
        card,
        json!([{"kind":"REPLACEMENT","abilityId":"test.enter",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterCount":2,
                "counterKind":"+1/+1","grantKeyword":"fear"}}]}]),
    );
    run(
        &mut w,
        card,
        json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD"}),
    );
    let new = *w.permanents.ids().last().unwrap();
    let view = InterpEnv::object(&w, new).unwrap();
    assert!(view.keywords.contains("FEAR"));
    assert_eq!(view.counters.get("+1/+1"), Some(&2));
}

/// REQ-DSL-010. CR 120.2b, 608.2h. Several creatures deal their damage in one batch.
#[test]
fn req_dsl_010_several_sources_deal_damage_at_once() {
    let (mut w, source) = main_phase();
    let more = put(&mut w, P1, ZoneKind::Battlefield);
    let victim = put(&mut w, P2, ZoneKind::Battlefield);
    face(&mut w, victim).toughness = face(&mut w, source).toughness.clone();
    live(&mut w);
    let total: i64 = [source, more]
        .iter()
        .filter_map(|&id| InterpEnv::object(&w, id).unwrap().power)
        .sum();
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$victim".into(), vec![Referent::Object(victim)]);
    let mark = w.events.log().len();
    run_as(
        &mut w,
        &ctx,
        json!({"op":"BITE","source":mine(),"target":{"ref":"BOUND","var":"$victim"}}),
    );
    let damage: Vec<Vec<i64>> = w
        .events
        .log()
        .batches_since(mark as u64)
        .iter()
        .map(|batch| {
            let hits = batch
                .events
                .iter()
                .filter_map(|e| match e.instance.event() {
                    GameEvent::Damage { amount, .. } => Some(*amount),
                    _ => None,
                });
            hits.collect()
        })
        .filter(|hits: &Vec<i64>| !hits.is_empty())
        .collect();
    assert_eq!(damage.len(), 1);
    assert_eq!((damage[0].len(), damage[0].iter().sum()), (2, total));
}

/// REQ-DSL-010. CR 608.2d, 701.23. An opponent splits what was found, two cards and the rest.
#[test]
fn req_dsl_010_split_search_with_two_chosen_cards() {
    let (w, source) = main_phase();
    let library = json!({"zones":["LIBRARY"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
    let step = json!({"op":"SEARCH_LIBRARY","player":{"ref":"CONTROLLER"},"selector":library,
        "count":{"LITERAL":3},"toZone":"HAND","reveal":true,"remainderZone":"BATTLEFIELD",
        "remainderTapped":true,"splitCount":2,"splitChooser":{"ref":"EACH_OPPONENT"}});
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    let ctx = super::environment::context(P1, source);
    let found = w.library(P1).to_vec();
    let after = play(&w, &ctx, step.clone(), |q| {
        let splits = q.chooser == P2;
        let objects = found[..if splits { 2 } else { 3 }].to_vec();
        assert!(!splits || (q.min, q.max) == (2, 2));
        Some(ChoiceResponse::SubmitObjectSelection { objects })
    });
    assert_eq!(after.zones.contents(ZoneId::Hand(P1)).len(), 3);
    let new = *after.permanents.ids().last().unwrap();
    assert_ne!(new, source);
    assert!(after.permanents.get(new).unwrap().status().tapped);
    for (key, value) in [("splitCount", json!(1)), ("remainderTapped", json!(false))] {
        let mut bad = step.clone();
        bad[key] = value;
        refused(bad);
    }
}

/// REQ-LAYER-003. CR 205.1b, 607.2d, 613.1d. The chosen type is added in one zone off the battlefield.
#[test]
fn req_layer_003_chosen_type_in_a_graveyard() {
    let (mut w, source) = main_phase();
    let [yard, theirs] = [P1, P2].map(|p| put(&mut w, p, ZoneKind::Graveyard));
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.type","effects":[{"type":"CHAR","layer":"4",
            "affected":{"zones":["GRAVEYARD"],"op":"AND","conditions":[
                {"pred":"IS_CREATURE"},{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]},
            "modification":{"op":"ADD_TYPES","chosenSubtype":true}}]}]),
    );
    w.memories.get_mut_or_default(source).set_choice(
        "chosenType",
        crate::memory::ChoiceValue::CreatureType("Goblin".into()),
    );
    live(&mut w);
    let goblin = |id| {
        let view = InterpEnv::object(&w, id).unwrap();
        view.characteristics.subtypes.contains("Goblin")
    };
    assert!(goblin(yard));
    assert!(!goblin(theirs) && !goblin(source));
}

/// REQ-DSL-011. CR 122.1, 608.2d. A kind of counter is chosen among those that are there.
#[test]
fn req_dsl_011_kind_of_counter_as_a_choice() {
    let (mut w, source) = main_phase();
    for kind in ["charge", "quest"] {
        run(
            &mut w,
            source,
            json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,
                "count":{"LITERAL":1}}),
        );
    }
    let step = json!({"op":"CHOOSE_FROM","choice":{"chooser":{"ref":"CONTROLLER"},
            "kind":"COUNTER_KIND","candidates":{"SELECTOR":mine()}},"bind":"$kind",
        "body":[{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":{"chosen":"$kind"},
            "count":{"LITERAL":2}}]});
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    let ctx = super::environment::context(P1, source);
    let after = play(&w, &ctx, step, |q| {
        matches!(q.payload, ChoicePayload::ChooseOptionOrValue { .. }).then(|| {
            ChoiceResponse::SubmitChoiceValue {
                value: crate::choice::ChoiceValue::Text("quest".into()),
            }
        })
    });
    let counters = InterpEnv::object(&after, source).unwrap().counters;
    assert_eq!((counters["charge"], counters["quest"]), (1, 3));
    let has = json!({"pred":"HAS_COUNTER","kind":{"chosen":"$kind"}});
    let has: PredicateAST = serde_json::from_value(has).unwrap();
    for (kind, want) in [("quest", true), ("spark", false)] {
        let mut ctx = ctx.clone();
        ctx.chosen
            .insert("$kind".into(), ChosenValue::Word(kind.into()));
        let view = InterpEnv::object(&w, source).unwrap();
        let found = crate::interp::eval_predicate_object(&w, &ctx, &has, &view);
        assert_eq!(found, Ok(want));
    }
    let put = |kind: Value| json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,"count":{"LITERAL":1}});
    refused(put(json!("$kind")));
    refused(put(json!({"chosen":"kind"})));
}

/// REQ-CAST-004. CR 106.12, 614.1a. A land makes another type of mana, in the same amount.
#[test]
fn req_cast_004_same_amount_of_another_type() {
    let (mut w, source) = main_phase();
    let law = |extra: Value| {
        let mut law = json!({"type":"RULE","kind":"MANA_RULE","action":"PRODUCE_INSTEAD",
            "objects":mine(),"sameAmount":true});
        for (key, value) in extra.as_object().unwrap() {
            law[key] = value.clone();
        }
        law
    };
    set(&mut w, source, rule(law(json!({"mana":"{C}"}))));
    let land = tapper(
        &mut w,
        json!({"mana":"{U}{U}","player":{"ref":"CONTROLLER"}}),
    );
    w.activate_mana_ability(P1, land, "test.tap").unwrap();
    assert_eq!(w.mana_pool(P1).count(ManaType::Colorless), 2);
    assert_eq!(w.mana_pool(P1).len(), 2);
    let fault = |v: Value| {
        super::payments::land_output::output_law_fault(&serde_json::from_value(v).unwrap())
    };
    assert!(fault(law(json!({"mana":"{C}"}))).is_none());
    assert!(fault(law(json!({"mana":"{C}{C}"}))).is_some());
    assert!(fault(law(json!({"mana":"{C}","sameAmount":false}))).is_some());
}
