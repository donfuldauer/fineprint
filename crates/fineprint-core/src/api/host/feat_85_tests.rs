// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Players fixed in abilities that effects give, modes that an opponent chooses, piles of blockers
//! at random, costs of a declaration and mana of any type for one spell (REQ-DSL-010,
//! REQ-CAST-001, REQ-TURN-002). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, Status};
use crate::events::Step;
use crate::interp::{EvalContext, InterpEnv};
use crate::mana::{ManaType, ManaUnit};
use crate::permanent::{AttackState, AttackTarget};
use fineprint_dsl::ability::{RuleKind, StepId};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use std::collections::BTreeSet;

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

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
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

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn number(n: i64) -> Value {
    json!({"LITERAL":n})
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn attack(w: &mut World, id: ObjectId) {
    let attack = AttackState::Attacking(Some(AttackTarget::Player(P2)));
    w.permanents.set_attack(id, attack).unwrap();
}

fn captured() -> Value {
    json!({"ref":"BOUND","var":"$p"})
}

/// `body` once for each opponent, who is `$p` in it.
fn for_opponents(body: Value) -> Value {
    json!({"op":"FOR_EACH","iterator":{"ref":"EACH_OPPONENT"},"bind":"$p","body":body})
}

fn this_turn(effects: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","effects":effects,
        "duration":{"kind":"UNTIL_END_OF_TURN"}})
}

fn grant(ability: Value) -> Value {
    this_turn(json!([{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
        "modification":{"op":"ADD_ABILITY","ability":ability}}]))
}

fn abilities(w: &World, id: ObjectId) -> String {
    let view = InterpEnv::object(w, id).unwrap();
    serde_json::to_string(&view.characteristics.abilities).unwrap()
}

fn hit(from: ObjectId, player: Value) -> (EvalContext, Value) {
    let ctx = super::environment::context(P1, from);
    let step = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":player,
        "amount":number(1)});
    (ctx, step)
}

/// REQ-DSL-010. CR 608.2h, 702.16k. A player is fixed in the ability that an effect gives; a
/// variable that the ability binds itself is its own.
#[test]
fn req_dsl_010_player_fixed_in_a_given_ability() {
    let protect = json!({"kind":"KEYWORD","abilityId":"test.safe","keyword":"PROTECTION",
        "params":{"from":[{"player":captured()}]}});
    let give = for_opponents(json!([grant(protect)]));
    let (mut w, source) = main_phase();
    run(&mut w, source, give);
    live(&mut w);
    let rules = w.live_rules().unwrap();
    let from = |p: PlayerId| {
        rules.entries(RuleKind::TargetingRule).iter().any(|e| {
            e.modification.params.get("source_player") == Some(&json!(p.get()))
                && e.modification.params.get("target_object") == Some(&json!(source.get()))
        })
    };
    assert!(from(P2) && !from(P1));

    let own = json!({"kind":"TRIGGERED","abilityId":"test.own","functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":{"pred":"IS_CREATURE"},
            "bind":{"player":"$p"}}},
        "effect":[{"op":"LOSE_LIFE","player":captured(),"amount":number(1)}]});
    let (mut w, source) = main_phase();
    run(&mut w, source, for_opponents(json!([grant(own)])));
    live(&mut w);
    assert!(abilities(&w, source).contains("\"var\":\"$p\""));
}

/// REQ-DSL-010. CR 608.2h. A card enters with an ability about a player who is known only then.
#[test]
fn req_dsl_010_entry_with_an_ability_about_a_captured_player() {
    let upkeep = json!({"kind":"TRIGGERED","abilityId":"test.upkeep",
        "functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":captured()},
        "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":captured(),
            "amount":number(1)}]});
    let enter = for_opponents(json!([{"op":"MOVE","objects":{"ref":"SELF"},
        "toZone":"BATTLEFIELD","underControlOf":me(),"enterAs":{"cardTypes":["Enchantment"],
            "compiledAbilities":[upkeep],"loseOtherAbilities":true}}]));
    assert!(!refused(
        "Creature",
        json!([{"kind":"TRIGGERED","abilityId":"test.dies","functionsIn":["BATTLEFIELD"],
            "trigger":{"mode":"EVENT","event":{"kind":"DIES","subject":{"ref":"SELF"}}},
            "effect":[enter.clone()]}])
    ));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Enchantment");
    let aura = json!([{"kind":"KEYWORD","abilityId":"test.enchant","keyword":"ENCHANT",
        "params":{"object":{"pred":"IS_CREATURE"}}}]);
    face(&mut w, card).subtypes = vec!["Aura".into()];
    set(&mut w, card, aura);
    let before = w.permanents.ids();
    run(&mut w, card, enter);
    live(&mut w);
    let new = w.permanents.ids();
    let new = *new.iter().find(|id| !before.contains(id)).unwrap();
    let view = InterpEnv::object(&w, new).unwrap();
    assert!(
        view.characteristics.subtypes.is_empty(),
        "no Aura, so it stays"
    );
    assert!(w.permanents.attached_to(new).is_none());
    assert!(!abilities(&w, new).contains("$p"));
    let mut heard = |p: PlayerId| {
        w.begin_turn(p).unwrap();
        let start = w.play.waiting.len();
        w.phase_triggers(StepId::Upkeep);
        w.play.waiting.len() - start
    };
    assert_eq!((heard(P2), heard(P1)), (1, 0));
}

/// REQ-DSL-013. CR 702.16. A resolved effect protects a player from another one.
#[test]
fn req_dsl_013_player_protected_from_a_player() {
    let theirs = json!({"pred":"CONTROLLED_BY","player":captured()});
    let mut attached = theirs.clone();
    attached["zones"] = json!(["BATTLEFIELD"]);
    let safe = for_opponents(json!([this_turn(json!([
        {"type":"RULE","kind":"TARGETING_RULE","keyword":"PROTECTION","sources":"ANY",
            "target_player":me(),"source_player":captured()},
        {"type":"RULE","kind":"SBA_RULE","rule":"PROTECTION","player":me(),
            "attachments":attached},
        {"type":"RULE","kind":"DAMAGE_RULE","ability":{"kind":"REPLACEMENT",
            "abilityId":"test.shield","match":{"event":"DAMAGE_DEALT","affected":me(),
                "filters":{"source":theirs}},"replaceWith":[{"op":"PREVENT"}]}}
    ]))]));
    let act = json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"TAP_SOURCE"}],
        "limits":[{"perGame":1}],"effect":[safe.clone()]}]);
    assert!(!refused("Artifact", act));
    let (mut w, source) = main_phase();
    let own = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let foe = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    run(&mut w, source, safe);
    live(&mut w);
    let rules = w.live_rules().unwrap();
    let entries = rules.entries(RuleKind::TargetingRule);
    let [one] = &entries[..] else {
        panic!("one rule")
    };
    assert_eq!(one.modification.params["source_player"], json!(P2.get()));
    assert_eq!(one.modification.params["target_player"], json!(P1.get()));
    let start = life(&w, P1);
    let (mut ctx, step) = hit(foe, json!({"ref":"EACH_OPPONENT"}));
    ctx.controller = P2;
    run_as(&mut w, &ctx, step);
    assert_eq!(life(&w, P1), start);
    let (ctx, step) = hit(own, me());
    run_as(&mut w, &ctx, step);
    assert_eq!(life(&w, P1), start - 1);
}

/// REQ-CAST-001. CR 601.2b, 700.2e. An opponent chooses the mode of a spell, whose targets that
/// opponent controls.
#[test]
fn req_cast_001_an_opponent_chooses_the_mode() {
    let chosen = json!({"ref":"REMEMBERED","key":"chosenPlayer"});
    let law = |choose: &str| {
        json!({"kind":"STATIC","abilityId":"test.who","functionsIn":["STACK"],
            "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"CHOOSE_AT_CAST",
                "choose":choose}]})
    };
    let modal = json!({"kind":"SPELL","abilityId":"test.spell","effect":[],"modes":{"min":1,
        "max":1,"modes":[{"id":"a","effect":[gain(number(3))]},
        {"id":"b","targets":[{"slot":0,"min":0,"max":2,"selector":{"zones":["BATTLEFIELD"],
            "op":"AND","conditions":[{"pred":"IS_CREATURE"},
                {"pred":"CONTROLLED_BY","player":chosen}]}}],
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}},
                {"op":"GAIN_LIFE","player":chosen,"amount":number(2)}]}]}});
    let both = json!([modal, law("OPPONENT_MODES")]);
    assert!(!refused("Sorcery", both.clone()));
    assert!(refused("Sorcery", json!([modal, law("OPPONENT_MODE")])));
    let (mut w, own) = main_phase();
    let foe = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let held = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    set(&mut w, held, both);
    cost(&mut w, held, "{0}");
    let mut choosers = vec![];
    let mut w = act_with(&w, cast_of(held, 0, "NORMAL"), |q| match &q.payload {
        ChoicePayload::ChooseModes { .. } => {
            choosers.push(q.chooser);
            Some(ChoiceResponse::SelectModes { modes: vec![1] })
        }
        ChoicePayload::ChooseTargets { slots, .. } => {
            choosers.push(q.chooser);
            assert_eq!(slots[0].legal, [ChoiceTarget::Object(foe)]);
            Some(ChoiceResponse::SelectTargets {
                targets: vec![vec![ChoiceTarget::Object(foe)]],
            })
        }
        _ => pay(q),
    });
    assert_eq!(choosers, [P2, P1]);
    let start = life(&w, P2);
    resolve(&mut w);
    assert!(w.permanents.get(foe).is_none() && w.permanents.get(own).is_some());
    assert_eq!(life(&w, P2), start + 2);
}

/// REQ-CAST-001. CR 609.4b, 118.9. Mana of any type pays the mana cost of one spell, once.
#[test]
fn req_cast_001_any_mana_for_one_spell() {
    let law = |more: Value| {
        let mut law = json!({"type":"RULE","kind":"MANA_RULE","action":"SPEND_AS",
            "as":"ANY_TYPE","players":me(),"oneSpell":true});
        for (k, v) in more.as_object().unwrap() {
            law[k] = v.clone();
        }
        this_turn(json!([law]))
    };
    let taps = |step: Value| {
        json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":[{"cost":"TAP_SOURCE"}],
            "effect":[step]}])
    };
    assert!(!refused("Artifact", taps(law(json!({})))));
    for bad in [
        json!({"oneSpell":false}),
        json!({"as":"ANY_COLOR"}),
        json!({"purposes":["spell"]}),
    ] {
        assert!(refused("Artifact", taps(law(bad))));
    }
    let (mut w, source) = main_phase();
    let card = |w: &mut World| {
        let id = put(w, P1, ZoneKind::Hand, "Sorcery");
        set(
            w,
            id,
            json!([{"kind":"SPELL","abilityId":"test.spell","effect":[gain(number(1))]}]),
        );
        cost(w, id, "{G}{G}{1}");
        id
    };
    let (first, second) = (card(&mut w), card(&mut w));
    add_mana(&mut w, ManaType::Red, 6);
    let open = |w: &World, id| w.priority_actions(P1).contains(&cast_of(id, 0, "NORMAL"));
    assert!(!open(&w, first));
    run(&mut w, source, law(json!({})));
    live(&mut w);
    assert!(open(&w, first) && open(&w, second));
    let w = act_with(&w, cast_of(first, 0, "NORMAL"), pay);
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(w.mana_pool(P1).units().len(), 3);
    let mut w = w;
    resolve(&mut w);
    assert!(!open(&w, second), "the permission is used up");
}

fn keeps_vigil(price: Value) -> Value {
    json!([{"kind":"KEYWORD","abilityId":"test.a","keyword":"HASTE"},
        {"kind":"KEYWORD","abilityId":"test.b","keyword":"VIGILANCE"},
        {"kind":"STATIC","abilityId":"test.price","effects":[
            {"type":"RULE","kind":"ATTACK_COST","attackers":{"ref":"SELF"},"cost":[price]},
            {"type":"RULE","kind":"BLOCK_COST","blockers":{"ref":"SELF"},"cost":[price]}]}])
}

/// REQ-TURN-002. CR 508.1h, 509.1d. A cost to attack or block is paid by tapping a creature that is
/// not part of the declaration.
#[test]
fn req_turn_002_cost_paid_by_a_creature_that_stays_out() {
    let price = json!({"cost":"TAP_OBJECTS","count":number(1),"selector":{
        "zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"CONTROLLED_BY","player":me()},
            {"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND","var":"$declared"}}]}});
    let law = keeps_vigil(price);
    assert!(!refused("Creature", law.clone()));
    let (mut w, other) = main_phase();
    let guard = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    set(&mut w, guard, law.clone());
    let ready = json!([{"kind":"KEYWORD","abilityId":"test.a","keyword":"HASTE"},
        {"kind":"KEYWORD","abilityId":"test.b","keyword":"VIGILANCE"}]);
    set(&mut w, other, ready);
    w.permanents.set_tapped(other, false).unwrap();
    w.begin_phase(Phase::Combat).unwrap();
    let declare = |with: Vec<ObjectId>| {
        let attacks: Vec<_> = with
            .into_iter()
            .map(|id| (id, ChoiceTarget::Player(P2)))
            .collect();
        let start = ChoiceSession::start(w.clone(), |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.combat_step(Step::DeclareAttackers, P1, c)
        });
        let mut session = start.unwrap();
        while let Some(q) = session.pending().cloned() {
            let answer = match &q.payload {
                ChoicePayload::DeclareAttackers { .. } => ChoiceResponse::SubmitAttackers {
                    attacks: attacks.clone(),
                },
                _ => pay(&q).unwrap_or(q.default_on_timeout),
            };
            session.submit(q.request_id, answer).ok()?;
        }
        match session.status() {
            Status::Done { state, .. } => Some(state.clone()),
            _ => None,
        }
    };
    let alone = declare(vec![guard]).expect("paid with the other creature");
    assert!(alone.permanents.get(other).unwrap().status().tapped);
    assert!(!alone.permanents.get(guard).unwrap().status().tapped);
    assert!(alone.play.combat.declaring.is_empty());
    let together = declare(vec![guard, other]);
    assert!(together.is_none_or(|w| !w.permanents.get(other).unwrap().status().tapped
        && !w.has_attackers()));

    // As a blocker.
    let (mut w, foe) = main_phase();
    let guard = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let idle = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    set(&mut w, guard, law);
    w.begin_phase(Phase::Combat).unwrap();
    attack(&mut w, foe);
    let w = answered(
        &w,
        |w, c| w.combat_step(Step::DeclareBlockers, P1, c),
        move |q| match &q.payload {
            ChoicePayload::DeclareBlockers { .. } => Some(ChoiceResponse::SubmitBlockers {
                blocks: vec![(guard, vec![foe])],
            }),
            _ => pay(q),
        },
    );
    assert!(w.permanents.get(idle).unwrap().status().tapped);
    assert!(!w.permanents.get(guard).unwrap().status().tapped);
}

/// REQ-TURN-002. CR 509.1. Instead of declaring blockers, the defending player makes piles, and
/// chance gives each attacker one of them.
#[test]
fn req_turn_002_blockers_in_random_piles() {
    let law = |more: Value| {
        let mut law = json!({"type":"RULE","kind":"BLOCK_REQUIREMENT",
            "players":{"players":"ALL_PLAYERS"},"randomPiles":true});
        for (k, v) in more.as_object().unwrap() {
            law[k] = v.clone();
        }
        this_turn(json!([law]))
    };
    let cast = |step: Value| json!([{"kind":"SPELL","abilityId":"test.spell","effect":[step]}]);
    assert!(!refused("Sorcery", cast(law(json!({})))));
    assert!(refused("Sorcery", cast(law(json!({"randomPiles":1})))));
    assert!(refused(
        "Sorcery",
        cast(law(json!({"blockers":{"ref":"SELF"}})))
    ));
    let (mut w, first) = main_phase();
    let second = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let flier = json!([{"kind":"KEYWORD","abilityId":"test.fly","keyword":"FLYING"}]);
    set(&mut w, second, flier);
    let guards = [
        put(&mut w, P2, ZoneKind::Battlefield, "Creature"),
        put(&mut w, P2, ZoneKind::Battlefield, "Creature"),
    ];
    run(&mut w, first, law(json!({})));
    w.begin_phase(Phase::Combat).unwrap();
    attack(&mut w, first);
    attack(&mut w, second);
    let mut seen = BTreeSet::new();
    for seed in 0..12_u64 {
        let mut w = w.clone();
        for _ in 0..seed {
            w.game.prng_mut().next_bounded(2);
        }
        let mut asked = 0;
        let w = answered(
            &w,
            |w, c| w.combat_step(Step::DeclareBlockers, P1, c),
            |q| {
                assert_eq!(q.chooser, P2);
                assert!(!matches!(q.payload, ChoicePayload::DeclareBlockers { .. }));
                asked += 1;
                Some(ChoiceResponse::SubmitObjectSelection {
                    objects: if asked == 1 { guards.to_vec() } else { vec![] },
                })
            },
        );
        // Both are in the first pile, and neither can block the flier.
        let blocked = crate::combat::DamageHost::blockers_of(&w, first).len();
        assert!(crate::combat::DamageHost::blockers_of(&w, second).is_empty());
        assert!(blocked == 0 || blocked == 2);
        seen.insert(blocked);
    }
    assert_eq!(seen.len(), 2);
}
