// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Integration checks for actions spanning several host adapters.
use super::super::test_support::{P1, P2};
use super::host_tests::{with_choices, world};
use super::*;
use crate::actions::ActionHost;
use crate::casting::{CostAction, CostHost, CostResource, PayState};
use crate::effects::EffectHost;
use crate::interp::{InterpEnv, PlayerStat, Referent};
use crate::mana::ManaType;
use crate::permanent::{AttackState, AttackTarget};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::effect::{DurationAST, Instruction, TapAction};
use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST, ValueExpressionAST, Zone};
use serde_json::json;

fn face_mut(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).expect("live").card;
    &mut Arc::make_mut(&mut w.defs)
        .get_mut(&card)
        .expect("synthetic definition")
        .faces[0]
}

fn own_turn(w: &mut World) {
    w.game.set_active_player(Some(P1)).expect("active");
    w.game.set_turn_number(1);
    w.begin_turn(P1).expect("turn");
    w.begin_phase(Phase::PrecombatMain).expect("main");
}

/// REQ-API-002. Intrinsic abilities are available only to the controller,
/// produce the correct type once and empty at the next boundary.
#[test]
fn req_api_002_intrinsic_mana_and_foretell() {
    for (subtype, kind) in [
        ("Plains", ManaType::White),
        ("Island", ManaType::Blue),
        ("Swamp", ManaType::Black),
        ("Mountain", ManaType::Red),
        ("Forest", ManaType::Green),
    ] {
        let (mut w, source) = world(2, 1);
        let face = face_mut(&mut w, source);
        face.card_types = vec!["Land".into()];
        face.subtypes = vec![subtype.into()];
        face.supertypes = vec!["Snow".into()];
        own_turn(&mut w);
        w.permanents.set_tapped(source, false).expect("untap");
        let ability_id = format!("intrinsic:{subtype}");
        let action = ChoiceResponse::Activate {
            object: source,
            ability_id: ability_id.clone(),
        };
        assert_eq!(w.production(source, &ability_id), Some(vec![kind]));
        assert!(w.priority_actions(P1).contains(&action));
        assert!(!w.priority_actions(P2).contains(&action));
        let hand = GameStartHost::hand(&w, P1)[0];
        face_mut(&mut w, hand).abilities.push(
            serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"alternate","keyword":"FORETELL",
                "params":{"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}
            }))
            .expect("keyword"),
        );
        with_choices(w, |w, c| {
            w.take_action(P1, &action, c).expect("produce");
            assert_eq!(w.mana_pool(P1).len(), 1);
            let events = crate::api::domain::collect(w, 0, w.play.domain.clone(), Vec::new());
            assert!(events.windows(2).any(|pair| matches!(pair,[
                Domain::CostPaid {source:a,..}, Domain::AbilityActivated {source:b,..}
            ] if *a == source && *b == source)));
            assert!(w.activate_mana_ability(P1, source, &ability_id).is_err());
            let special = ChoiceResponse::SpecialAction {
                kind: "FORETELL".into(),
                object: hand,
            };
            assert!(!w.priority_actions(P1).contains(&special));
            w.permanents.set_tapped(source, false).expect("untap");
            w.take_action(P1, &action, c).expect("again");
            assert!(w.priority_actions(P1).contains(&special));
            w.take_action(P1, &special, c).expect("foretell");
            assert_eq!(w.mana_pool(P1).len(), 0);
            let exile = w.zones.contents(ZoneId::Exile)[0];
            assert_eq!(w.knowledge().can_identify(&w.zones, P1, exile), Ok(true));
            assert_eq!(w.knowledge().can_identify(&w.zones, P2, exile), Ok(false));
            w.game.set_turn_number(3);
            w.permanents.set_tapped(source, false).expect("untap");
            assert!(
                w.cast_candidates(P1)
                    .iter()
                    .any(|v| v.object == exile && v.cast_mode == "FORETELL")
            );
            w.take_action(P1, &action, c).expect("float");
            w.empty_mana_pools().expect("boundary");
            assert_eq!(w.mana_pool(P1).len(), 0);
        });
    }
}

/// REQ-API-002. Resource payments, combat queries, and cost zone changes
/// agree with the selector interpreter, including the departed object's LKI.
#[test]
fn req_api_002_live_costs_and_queries() {
    let (mut w, source) = world(4, 3);
    own_turn(&mut w);
    assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(20));
    assert_eq!(w.player_stat(P1, &PlayerStat::HandSize), Some(3));
    assert_eq!(w.player_stat(P2, &PlayerStat::LibrarySize), Some(4));
    assert_eq!(w.player_stat(P2, &PlayerStat::Speed), Some(0));
    assert!(!w.has_max_speed(P1));
    assert_eq!(w.devotion(P1, &["G".to_owned()]), 1);
    assert_eq!(w.devotion(P2, &["G".to_owned()]), 0);
    assert_eq!(w.mana_value(source), 2);
    assert_eq!(w.mana_spent_to_cast(source, None), 0);
    assert_eq!(w.text_token_value(source, "missing"), None);
    assert!(w.spells_cast_this_turn().is_empty());
    assert!(w.creatures_died_this_turn().is_empty());
    assert_eq!(w.defending_player(source), None);
    w.permanents
        .set_attack(
            source,
            AttackState::Attacking(Some(AttackTarget::Player(P2))),
        )
        .expect("attack");
    assert_eq!(w.defending_player(source), Some(P2));
    w.permanents
        .attach(source, AttachTarget::Player(P2))
        .expect("attach");
    assert_eq!(w.attached_to(source), Some(Referent::Player(P2)));
    w.permanents.clear_all_combat();
    for res in [
        CostResource::Energy,
        CostResource::Loyalty,
        CostResource::Life,
    ] {
        let initial = w.resource(P1, source, res);
        w.adjust_resource(P1, source, res, 3).expect("add");
        w.adjust_resource(P1, source, res, -1).expect("pay");
        assert_eq!(w.resource(P1, source, res), initial + 2);
    }
    assert_eq!(
        w.player_stat(P1, &PlayerStat::Counters("energy".into())),
        Some(2)
    );
    w.pay_life(P1, 2).expect("pay");
    assert!(w.pay_life(P1, 21).is_err());
    let untap = CostAction::Untap;
    assert_eq!(w.eligible(P1, source, &untap, None), vec![source]);
    w.apply(P1, source, &untap, &[source]).expect("untap");
    assert_eq!(w.waterbend_tappers(P1), vec![source]);
    assert!(w.foods(P1).is_empty());
    w.apply(P1, source, &CostAction::Tap, &[source])
        .expect("tap");
    let put = CostAction::PutCounters {
        kind: "test".into(),
        amount: 2,
    };
    let remove = CostAction::RemoveCounters {
        kind: "test".into(),
        amount: 2,
    };
    w.apply(P1, source, &put, &[source]).expect("put");
    assert_eq!(w.eligible(P1, source, &remove, None), vec![source]);
    w.apply(P1, source, &remove, &[source]).expect("remove");
    assert!(w.eligible(P1, source, &remove, None).is_empty());
    let hand = GameStartHost::hand(&w, P1);
    let pick = w.choose_random(P1, source, &hand, 2);
    assert_eq!(pick.len(), 2);
    w.apply(P1, source, &CostAction::Discard { random: true }, &pick)
        .expect("discard");
    assert_eq!(w.player_stat(P1, &PlayerStat::GraveyardSize), Some(2));
    let library = w.library(P1)[0];
    let exile = CostAction::Exile {
        zone: Zone::Library,
    };
    assert!(
        w.apply(P1, source, &exile, &[library])
            .expect("exile")
            .library_touching
    );
    for action in [CostAction::ReturnToHand, CostAction::Sacrifice] {
        let mut branch = w.clone();
        assert_eq!(branch.eligible(P1, source, &action, None), vec![source]);
        branch.apply(P1, source, &action, &[source]).expect("move");
        assert!(branch.object(source).is_none());
        let last = branch.lki(source).expect("lki");
        assert_eq!(last.power, Some(2));
        assert!(last.tapped);
        assert_eq!(
            branch.creatures_died_this_turn().len(),
            usize::from(action == CostAction::Sacrifice)
        );
    }
}

/// REQ-API-002. One effect sequence mutates live permanents, grants play
/// permission and schedules expiry in the shared cleanup step.
#[test]
fn req_api_002_instructions_and_cleanup() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        let objects: ObjectSelectorAST =
            serde_json::from_value(json!({"zones":["BATTLEFIELD"]})).expect("selector");
        for action in [TapAction::Untap, TapAction::Tap] {
            w.instruction(
                c,
                &ctx,
                &Instruction::TapOrUntap {
                    objects: objects.clone(),
                    action,
                },
            )
            .expect("tap state");
            assert_eq!(
                w.object(id).expect("object").tapped,
                action == TapAction::Tap
            );
        }
        let count = ValueExpressionAST::Literal(1);
        for (ins, n) in [
            (
                Instruction::PutCounters {
                    objects: objects.clone(),
                    kind: "charge".into(),
                    count: count.clone(),
                },
                1,
            ),
            (
                Instruction::RemoveCounters {
                    objects: objects.clone(),
                    kind: "charge".into(),
                    count,
                },
                0,
            ),
        ] {
            w.instruction(c, &ctx, &ins).expect("counter");
            assert_eq!(w.events.markers().counter(id, "charge"), n);
            let events = crate::api::domain::collect(w, 0, w.play.domain.clone(), Vec::new());
            assert!(events.iter().any(|e| matches!(e, Domain::CountersChanged{target:crate::view::Holder::Object(o),delta} if *o == id && *delta == if n==0 {-1} else {1})));
        }
        let prevent = Instruction::Prevent {
            duration: DurationAST::UntilEndOfTurn,
            source: None,
            recipients: None,
            amount: Some(ValueExpressionAST::Literal(1)),
            combat_only: None,
        };
        w.instruction(c, &ctx, &prevent).expect("prevent");
        assert_eq!(w.replacements.len(), 1);
        let exile = Instruction::ExileUntil {
            objects,
            duration: DurationAST::UntilEndOfTurn,
            face_down: None,
        };
        w.instruction(c, &ctx, &exile).expect("exile");
        assert!(w.zones.object(id).is_none());
        let exiled = w.zones.contents(ZoneId::Exile)[0];
        face_mut(w, exiled).card_types = vec!["Land".into()];
        let grant = Instruction::PlayPermissionGrant {
            objects: serde_json::from_value(json!({"zones":["EXILE"]})).expect("selector"),
            duration: DurationAST::UntilEndOfTurn,
            who: PlayerSelectorAST::Ref(ReferenceAST::Controller),
            also_as: None,
        };
        w.instruction(c, &ctx, &grant).expect("grant");
        assert!(w.land_candidates(P1).iter().any(|v| v.object == exiled));
        assert!(w.land_candidates(P2).is_empty());
        assert!(w.duration_already_ended(&DurationAST::WhileSourceOnBattlefield, Some(id)));
        w.end_of_turn_cleanup().expect("expire");
        assert!(w.replacements.is_empty());
        assert!(w.play.hooks.grants.is_empty());
        assert!(w.zones.object(exiled).is_none());
        assert_eq!(w.zones.contents(ZoneId::Battlefield).len(), 1);
    });
}

/// REQ-API-002. Upkeep triggers check their source at placement and resolution.
/// Changing its type before resolution stops the effect.
#[test]
fn req_api_002_intervening_condition() {
    for changed in [false, true] {
        let (mut w, source) = world(2, 0);
        own_turn(&mut w);
        face_mut(&mut w, source).abilities.push(
            serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"upkeep",
                "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":{"ref":"CONTROLLER"}},
                "interveningIf":{"pred":"IS_CREATURE"},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]
            }))
            .expect("trigger"),
        );
        with_choices(w, |w, c| {
            w.game.set_active_player(Some(P2)).expect("opponent");
            w.expire_effects(ExpiryPoint::BeginStep(Step::Upkeep))
                .expect("other upkeep");
            assert!(w.play.waiting.is_empty());
            w.game.set_active_player(Some(P1)).expect("controller");
            w.expire_effects(ExpiryPoint::BeginStep(Step::Upkeep))
                .expect("own upkeep");
            assert_eq!(w.play.waiting.len(), 1);
            w.place_triggers(&[P1, P2], c).expect("stack");
            assert_eq!(w.play.stack.len(), 1);
            if changed {
                face_mut(w, source).card_types = vec!["Artifact".into()];
            }
            w.resolve_top(c).expect("resolve");
            assert!(w.stack_is_empty());
            let events = crate::api::domain::collect(w, 0, w.play.domain.clone(), Vec::new());
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, Domain::TriggerPutOnStack { .. }))
            );
            assert_eq!(
                events
                    .iter()
                    .any(|e| matches!(e, Domain::StackResolved { .. })),
                !changed
            );
            assert_eq!(
                events.iter().any(|e| matches!(
                    e,
                    Domain::TriggerRemoved {
                        reason: crate::view::TriggerRemovedReason::InterveningIfFalse,
                        ..
                    }
                )),
                changed
            );
            assert_eq!(
                w.player_stat(P1, &PlayerStat::Life),
                Some(if changed { 20 } else { 22 })
            );
        });
    }
}

/// REQ-API-002. A targeted mode resolves only if its target remains legal.
/// A phased-out target cannot be chosen or affected.
#[test]
fn req_api_002_modal_target_recheck() {
    use crate::casting::{CastKind, CastRequest, CastState, CostChoice, Proposal};
    use crate::choice::ChoiceTarget;
    let (mut w, target) = world(2, 1);
    own_turn(&mut w);
    let object = GameStartHost::hand(&w, P1)[0];
    let face = face_mut(&mut w, object);
    face.card_types = vec!["Instant".into()];
    face.abilities.push(serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"modes","effect":[],
        "modes":{"min":1,"max":1,"modes":[
            {"id":"rest","effect":[]},
            {"id":"aim","targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"]}}],
             "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}
        ]}
    })).expect("modal spell"));
    let req = CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    assert_eq!(w.mode_spec(&req).expect("modes").labels, ["rest", "aim"]);
    let target_ref = ChoiceTarget::Object(target);
    assert_eq!(w.target_controller(target_ref), P1);
    assert_eq!(w.target_controller(ChoiceTarget::Player(P2)), P2);
    assert!(w.are_opponents(P1, P2));
    assert!(w.spell_supported(P1, object, w.face(object).expect("face")));
    assert!(w.source_has_quality(&req, object, "Instant"));
    let slots = w.target_slots(&req, &[1], &CostChoice::default());
    assert_eq!(slots[0].candidates, vec![target_ref]);
    let proposed = Proposal {
        modes: vec![1],
        targets: vec![vec![target_ref]],
        ..Proposal::default()
    };
    let id = w.put_on_stack(&req);
    w.finish_entry(&req, id, &proposed).expect("announced");
    for lost in [false, true] {
        with_choices(w.clone(), |w, c| {
            w.permanents.set_phased_out(target, lost).expect("phase");
            w.resolve_top(c).expect("resolve");
            assert!(w.stack_is_empty());
            assert_eq!(
                w.player_stat(P1, &PlayerStat::Life),
                Some(if lost { 20 } else { 22 })
            );
            assert_eq!(w.player_stat(P1, &PlayerStat::GraveyardSize), Some(1));
        });
    }
}

/// REQ-API-002. A trigger binds a disclosed event recipient and applies
/// its effect to that player, regardless of who controlled the source.
#[test]
fn req_api_002_damage_trigger_binding() {
    use crate::events::DamageTarget;
    let (mut w, source) = world(2, 0);
    own_turn(&mut w);
    face_mut(&mut w,source).abilities.push(serde_json::from_value(json!({
        "kind":"TRIGGERED","abilityId":"restore",
        "trigger":{"mode":"EVENT","event":{"kind":"DAMAGE_DEALT","subject":{"ref":"SELF"},
            "filters":{"combat":true,"recipient":{"pred":"IS_PLAYER"}},"bind":{"recipient":"$P"}}},
        "effect":[{"op":"GAIN_LIFE","player":{"ref":"BOUND","var":"$P"},"amount":{"LITERAL":1}}]
    })).expect("trigger"));
    with_choices(w, |w, c| {
        for combat in [false, true] {
            w.execute_one(GameEvent::Damage {
                source: Some(source),
                source_controller: Some(P1),
                target: DamageTarget::Player(P2),
                amount: 2,
                combat,
            })
            .expect("damage");
            assert_eq!(w.play.waiting.len(), usize::from(combat));
        }
        w.place_triggers(&[P1, P2], c).expect("place");
        w.resolve_top(c).expect("restore");
        assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(20));
        assert_eq!(w.player_stat(P2, &PlayerStat::Life), Some(17));
    });
}

/// REQ-DSL-014, REQ-DSL-015. Exercise real expansion, registration, and live state.
#[test]
fn req_dsl_014_action_heal_exert_detain() {
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    let (mut w, source) = world(3, 0);
    own_turn(&mut w);
    w.events.markers_mut().set_damage(source, 3);
    with_choices(w, move |w, c| {
        let mut ctx = crate::interp::EvalContext::new(P1);
        ctx.source = Some(source);
        for name in ["HEAL", "EXERT", "EXERT", "DETAIN"] {
            let mut k = KeywordInstanceAST::new(AbilityBase::new("a"), name);
            k.params =
                Some(serde_json::from_value(json!({"objects":{"ref":"SELF"}})).expect("selector"));
            for i in crate::keywords::expand_action(&k).expect("expand") {
                w.instruction(c, &ctx, &i).expect("action");
            }
        }
        assert_eq!(w.events.markers().damage(source), 0);
        let rules = w.play.hooks.flow.post.rule_effects().collect::<Vec<_>>();
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[2].1.modification.params["object"], source.get());
        assert!(w.untap_options(P1).forced.is_empty());
        w.untap(P2, &[], c).expect("other untap");
        assert!(w.untap_options(P1).forced.is_empty());
        w.untap(P1, &[], c).expect("actual untap");
        assert_eq!(w.untap_options(P1).forced, vec![source]);
    });
}

/// REQ-DSL-015. Firebending mana is retained only within combat.
#[test]
fn req_dsl_015_action_mana() {
    let (mut w, source) = world(2, 0);
    own_turn(&mut w);
    w.begin_phase(Phase::Combat).expect("phase");
    with_choices(w, move |w, c| {
        let mut ctx = crate::interp::EvalContext::new(P1);
        ctx.source = Some(source);
        for params in [
            json!({"mana":"{R}","amount":2,"keepUntil":"END_OF_COMBAT"}),
            json!({"mana":"{G}"}),
        ] {
            let i: Instruction = serde_json::from_value(
                json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params}),
            )
            .expect("native");
            w.instruction(c, &ctx, &i).expect("add");
        }
        assert_eq!(w.mana_pool(P1).len(), 3);
        w.empty_mana_pools().expect("step");
        assert_eq!(w.mana_pool(P1).len(), 2);
        w.begin_step(Step::EndOfCombat).expect("end");
        w.empty_mana_pools().expect("empty");
        assert_eq!(w.mana_pool(P1).len(), 0);
    });
}

/// REQ-DSL-014, REQ-DSL-015. Resume after each player's answer. A tie
/// records no win and both players may move their card independently.
#[test]
fn req_dsl_014_action_clash_learn_time_travel() {
    use crate::choice::{ChoiceSession, Status};
    use crate::events::CounterTarget;
    let (mut w, source) = world(3, 1);
    own_turn(&mut w);
    let discarded = w.zones.contents(ZoneId::Hand(P1))[0];
    let a = w.library(P1);
    let b = w.library(P2);
    w.execute_one(GameEvent::AddCounters {
        target: CounterTarget::Object(source),
        kind: "time".into(),
        amount: 1,
    })
    .expect("counter");
    let mut session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        let mut ctx = crate::interp::EvalContext::new(P1);
        ctx.source = Some(source);
        for id in [
            "native.action.clash",
            "native.action.learn",
            "native.action.time_travel",
        ] {
            let i = Instruction::NativeEffect(fineprint_dsl::effect::NativeEffectAST::new(id, 1));
            w.instruction(c, &ctx, &i)?;
        }
        Ok::<(), Interrupt>(())
    })
    .expect("session");
    let select = |id| ChoiceResponse::SubmitObjectSelection { objects: vec![id] };
    for (player, answer) in [
        (P1, ChoiceResponse::Yes),
        (P2, ChoiceResponse::No),
        (P1, select(discarded)),
        (P1, select(source)),
        (P1, ChoiceResponse::Yes),
    ] {
        let request = session.pending().expect("pending");
        assert_eq!(request.chooser, player);
        session.submit(request.request_id, answer).expect("answer");
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected further choice")
    };
    assert_eq!(state.library(P1), vec![a[2], a[0]]);
    assert_eq!(state.library(P2), b);
    assert_eq!(state.zones.contents(ZoneId::Graveyard(P1)).len(), 1);
    assert_eq!(state.zones.contents(ZoneId::Hand(P1)).len(), 1);
    assert_eq!(state.events.markers().counter(source, "time"), 2);
    assert_eq!(
        state
            .memories
            .get(source)
            .expect("record")
            .choice("action.clash.won"),
        Some(&crate::memory::ChoiceValue::Number(0))
    );
}

fn expanded_action(name: &str, params: serde_json::Value) -> Vec<Instruction> {
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    let mut keyword = KeywordInstanceAST::new(AbilityBase::new("test.action"), name);
    keyword.params = Some(serde_json::from_value(params).expect("params"));
    crate::keywords::expand_action(&keyword).expect("action expansion")
}

/// REQ-DSL-014. Airbend grants its owner the alternate cost on the new
/// exiled object, immediately. A subsequent move removes the permission.
#[test]
fn req_dsl_014_action_airbend() {
    let (mut w, source) = world(2, 1);
    own_turn(&mut w);
    with_choices(w, move |w, c| {
        let id = w.zones.contents(ZoneId::Hand(P1))[0];
        let mut ctx = environment::context(P1, source);
        ctx.targets.push(Some(Referent::Object(id)));
        for i in expanded_action("AIRBEND", json!({"objects":{"ref":"TARGET","slot":0}})) {
            w.instruction(c, &ctx, &i).expect("airbend");
        }
        let exile = w.zones.contents(ZoneId::Exile)[0];
        assert_ne!(id, exile);
        assert_eq!(w.play.exiled[&exile].0, P1);
        assert!(!w.cast_candidates(P1).iter().any(|m| m.object == exile));
        for _ in 0..2 {
            w.mana_pool_mut(P1)
                .add(crate::mana::ManaUnit::new(ManaType::Colorless, source));
        }
        assert!(
            w.cast_candidates(P1)
                .iter()
                .any(|m| m.object == exile && m.cast_mode == "AIRBEND")
        );
        assert!(!w.cast_candidates(P2).iter().any(|m| m.object == exile));
        w.execute_one(GameEvent::ZoneChange {
            object: exile,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::Other,
        })
        .expect("move");
        assert!(!w.cast_candidates(P1).iter().any(|m| m.object == exile));
    });
}

/// REQ-DSL-014. One two-mana card alone cannot pay evidence three.
/// The second selection completes the batch, tracking the original card.
#[test]
fn req_dsl_014_action_evidence() {
    use crate::choice::{ChoiceSession, Status};
    let (mut w, source) = world(2, 2);
    own_turn(&mut w);
    for object in w.zones.contents(ZoneId::Hand(P1)) {
        w.execute_one(GameEvent::ZoneChange {
            object,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause: ZoneChangeCause::Other,
        })
        .expect("graveyard");
    }
    let ids = w.zones.contents(ZoneId::Graveyard(P1));
    let proc = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        let ctx = environment::context(P1, source);
        for i in expanded_action("COLLECT_EVIDENCE", json!({"n":3})) {
            w.instruction(c, &ctx, &i)?;
        }
        Ok::<(), Interrupt>(())
    };
    let mut session = ChoiceSession::start(w, proc).expect("session");
    let request = session.pending().expect("select");
    session
        .submit(
            request.request_id,
            ChoiceResponse::SubmitObjectSelection {
                objects: vec![ids[0]],
            },
        )
        .expect("pay");
    let Status::Done { state, .. } = session.status() else {
        panic!("the only remaining card should be automatic")
    };
    assert_eq!(state.zones.contents(ZoneId::Exile).len(), 2);
    assert!(state.zones.contents(ZoneId::Graveyard(P1)).is_empty());
}

/// REQ-DSL-014. Recruit remembers the object in the graveyard,
/// independently of the discarded card's former identity in hand.
#[test]
fn req_dsl_014_action_recruit_discard() {
    let (mut w, source) = world(2, 0);
    own_turn(&mut w);
    with_choices(w, move |w, c| {
        let mut ctx = environment::context(P1, source);
        let instructions = expanded_action("RECRUIT", json!({}));
        for i in instructions
            .iter()
            .take_while(|i| !matches!(i, Instruction::If { .. }))
        {
            w.instruction(c, &ctx, i).expect("recruit");
        }
        w.install_links(&mut ctx);
        let discarded = w.zones.contents(ZoneId::Graveyard(P1));
        assert_eq!(discarded.len(), 1);
        assert_eq!(
            ctx.linked["action.recruit.discarded"],
            vec![Referent::Object(discarded[0])]
        );
    });
}
