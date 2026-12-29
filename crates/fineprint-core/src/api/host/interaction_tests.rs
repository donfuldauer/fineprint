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
                    maximum_total: None,
                    divided: None,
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
            choose_source: None,
            next_time: None,
            live_groups: None,
            include_controller: None,
            gain_prevented_life: None,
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
            exile_on_graveyard: None,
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

/// REQ-API-002, REQ-EVENT-001. CR 701.19a-c, 704.5f-h.
#[test]
fn req_api_002_regeneration_only_replaces_destruction() {
    for (lethal, forbidden, zero) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, false, true),
    ] {
        let (mut w, id) = world(3, 0);
        if zero {
            face_mut(&mut w, id).toughness = Some(ValueExpressionAST::Literal(0));
        }
        w.permanents.set_tapped(id, false).unwrap();
        w.permanents
            .set_attack(id, AttackState::Attacking(Some(AttackTarget::Player(P2))))
            .unwrap();
        with_choices(w, |w, c| {
            let ctx = environment::context(P1, id);
            let objects = ObjectSelectorAST::Ref(ReferenceAST::SelfRef);
            w.events
                .markers_mut()
                .set_damage(id, if lethal { 2 } else { 1 });
            w.instruction(
                c,
                &ctx,
                &Instruction::Regenerate {
                    objects: objects.clone(),
                },
            )
            .unwrap();
            assert!(!w.object(id).unwrap().tapped);
            assert_eq!(w.defending_player(id), Some(P2));
            assert!(w.events.markers().damage(id) > 0);
            if lethal {
                w.sba_pass(c).unwrap();
            } else {
                w.instruction(
                    c,
                    &ctx,
                    &Instruction::Destroy {
                        objects,
                        no_regeneration: Some(forbidden),
                    },
                )
                .unwrap();
            }
            if forbidden || zero {
                assert!(w.permanents.get(id).is_none());
                return;
            }
            assert!(w.object(id).unwrap().tapped);
            assert_eq!(w.events.markers().damage(id), 0);
            assert!(!w.object(id).unwrap().attacking);
            assert!(w.replacements.is_empty());
            w.sba_pass(c).unwrap();
            assert!(w.permanents.get(id).is_some());
        });
    }
}

/// REQ-SUB-001, REQ-LAYER-001. CR 707.2, 701.36a, 701.47a.
/// An existing Army gets the added subtype, but its copies do not.
#[test]
fn req_sub_001_copy_tokens_and_amass() {
    let (mut w, id) = world(3, 0);
    face_mut(&mut w, id).subtypes = vec!["Army".into()];
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        w.instruction(
            c,
            &ctx,
            &Instruction::Amass {
                subtype: None,
                n: ValueExpressionAST::Literal(2),
            },
        )
        .unwrap();
        assert!(
            w.object(id)
                .unwrap()
                .characteristics
                .subtypes
                .contains("Zombie")
        );
        assert_eq!(w.events.markers().counter(id, "+1/+1"), 2);
        let copy = Instruction::CreateCopyToken {
            count: None,
            of: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
            except: Some(
                [
                    ("power".into(), json!(5)),
                    ("colors".into(), json!(["red"])),
                ]
                .into(),
            ),
        };
        w.instruction(c, &ctx, &copy).unwrap();
        w.instruction(c, &ctx, &Instruction::Populate).unwrap();
        assert_eq!(w.permanents.ids().len(), 3);
        for token in w.permanents.ids().into_iter().filter(|&t| t != id) {
            let view = w.object(token).unwrap();
            assert!(!view.tapped);
            assert!(w.events.markers().counters(token).is_empty());
            assert_eq!(view.characteristics.subtypes, ["Army".into()].into());
            assert_eq!(view.characteristics.colors.bits(), 8);
            assert_eq!(
                view.characteristics.power,
                Some(ValueExpressionAST::Literal(5))
            );
        }
    });
}

/// REQ-SUB-001, REQ-SUB-002. CR 701.53a, 111.10, 122.5, 701.34a.
/// A rejected answer leaves the request and state intact. Replay must
/// repeat the same choices from either controller.
#[test]
fn req_sub_002_live_move_and_proliferate() {
    use crate::choice::{ChoiceSession, Status};
    for player in [P1, P2] {
        let (w, source) = world(3, 0);
        let (w, incubator) = with_choices(w, |w, c| {
            let mut ctx = environment::context(player, source);
            w.instruction(
                c,
                &ctx,
                &Instruction::Incubate {
                    n: ValueExpressionAST::Literal(2),
                },
            )
            .unwrap();
            let id = w
                .permanents
                .ids()
                .into_iter()
                .find(|&t| t != source)
                .unwrap();
            assert_eq!(w.object(id).unwrap().controller, Some(player));
            assert!(w.activation(id, "token0").is_some());
            let def = &w.defs[&w.zones.object(id).unwrap().card];
            assert_eq!(def.faces.len(), 2);
            assert!(def.faces[1].card_types.contains(&"Creature".into()));
            let from = ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 });
            ctx.targets.push(Some(Referent::Object(id)));
            let dest = ObjectSelectorAST::Ref(ReferenceAST::SelfRef);
            for (to, phased) in [(from.clone(), false), (dest.clone(), true), (dest, false)] {
                w.permanents.set_phased_out(source, phased).unwrap();
                assert_eq!(w.events.markers().counter(id, "+1/+1"), 2);
                w.instruction(
                    c,
                    &ctx,
                    &Instruction::MoveCounters {
                        from: from.clone(),
                        to,
                        kind: "+1/+1".into(),
                        count: ValueExpressionAST::Literal(1),
                    },
                )
                .unwrap();
            }
            assert_eq!(w.events.markers().counter(id, "+1/+1"), 1);
            assert_eq!(w.events.markers().counter(source, "+1/+1"), 1);
            w.instruction(
                c,
                &ctx,
                &Instruction::PutCounters {
                    maximum_total: None,
                    divided: None,
                    objects: from,
                    kind: "charge".into(),
                    count: ValueExpressionAST::Literal(3),
                },
            )
            .unwrap();
            (w.clone(), id)
        });
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
            world.instruction(
                c,
                &environment::context(player, source),
                &Instruction::Proliferate { choice: None },
            )
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().unwrap().clone();
        assert_eq!(request.chooser, player);
        let before = session.state_hash();
        assert!(
            session
                .submit(request.request_id, ChoiceResponse::PassPriority)
                .is_err()
        );
        assert_eq!(before, session.state_hash());
        assert_eq!(session.pending(), Some(&request));
        session
            .submit(
                request.request_id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![incubator],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unresolved proliferation")
        };
        assert_eq!(state.events.markers().counter(incubator, "charge"), 4);
        assert_eq!(state.events.markers().counter(incubator, "+1/+1"), 2);
        assert_eq!(state.events.markers().counter(source, "+1/+1"), 1);
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }
}

/// REQ-API-002, REQ-DSL-010. CR 601.2d, 608.2b.
/// Losing a recipient never reallocates its share or asks for a second split.
#[test]
fn req_api_002_announced_damage_is_not_redistributed() {
    use crate::casting::{CastKind, CastRequest, CastState, Proposal};
    use crate::choice::ChoiceTarget;
    let (mut w, first) = world(3, 1);
    own_turn(&mut w);
    let object = GameStartHost::hand(&w, P1)[0];
    let face = face_mut(&mut w, object);
    face.card_types = vec!["Instant".into()];
    face.abilities.push(serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"divide","targets":[{"slot":0,"min":1,"max":2,"selector":{"zones":["BATTLEFIELD"]}}],
        "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"TARGET","slot":0},"divided":true,"amount":{"LITERAL":3}}]
    })).unwrap());
    with_choices(w, |w, c| {
        w.instruction(
            c,
            &environment::context(P1, first),
            &Instruction::CreatePredefinedToken {
                kind: "d".into(),
                count: None,
            },
        )
        .unwrap();
        let second = w
            .permanents
            .ids()
            .into_iter()
            .find(|&t| t != first)
            .unwrap();
        let req = CastRequest {
            caster: P1,
            object,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let targets = [first, second].map(ChoiceTarget::Object);
        let proposal = Proposal {
            targets: vec![targets.to_vec()],
            division: Some(vec![(targets[0], 1), (targets[1], 2)]),
            ..Default::default()
        };
        assert!(w.spell_supported(P1, object, w.face(object).unwrap()));
        assert_eq!(w.division_total(&req, &proposal), Some(3));
        let id = w.put_on_stack(&req);
        w.finish_entry(&req, id, &proposal).unwrap();
        w.permanents.set_phased_out(second, true).unwrap();
        w.resolve_top(c).unwrap();
        assert_eq!(w.events.markers().damage(first), 1);
        assert_eq!(w.events.markers().damage(second), 0);
        assert!(w.stack_is_empty());
    });
}

/// REQ-API-002, REQ-DSL-010. CR 601.2d, 608.2b.
/// Losing a recipient never reallocates its share or asks for a second split.
#[test]
fn req_api_002_overlapping_divisions_keep_independent_shares() {
    use crate::casting::{CastKind, CastRequest, CastState, Proposal};
    use crate::choice::ChoiceTarget;
    let (mut w, first) = world(3, 1);
    own_turn(&mut w);
    let object = GameStartHost::hand(&w, P1)[0];
    let face = face_mut(&mut w, object);
    face.card_types = vec!["Instant".into()];
    face.abilities.push(serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"divide","targets":[{"slot":0,"min":1,"max":2,"selector":{"zones":["BATTLEFIELD"]}},{"slot":1,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"]}}],
        "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"TARGET","slot":0},"divided":true,"amount":{"LITERAL":3}},{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"TARGET","slot":1},"divided":true,"amount":{"LITERAL":4}}]
    })).unwrap());
    with_choices(w, |w, c| {
        w.instruction(
            c,
            &environment::context(P1, first),
            &Instruction::CreatePredefinedToken {
                kind: "d".into(),
                count: None,
            },
        )
        .unwrap();
        let second = w
            .permanents
            .ids()
            .into_iter()
            .find(|&t| t != first)
            .unwrap();
        let req = CastRequest {
            caster: P1,
            object,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let targets = [first, second].map(ChoiceTarget::Object);
        let proposal = Proposal {
            targets: vec![targets.to_vec(), vec![targets[0]]],
            division: Some(vec![(targets[0], 1), (targets[1], 2), (targets[0], 4)]),
            ..Default::default()
        };
        assert!(w.spell_supported(P1, object, w.face(object).unwrap()));
        assert_eq!(
            w.division_groups(&req, &proposal),
            vec![(Some(0), 3), (Some(1), 4)]
        );
        let id = w.put_on_stack(&req);
        w.finish_entry(&req, id, &proposal).unwrap();
        w.permanents.set_phased_out(second, true).unwrap();
        w.resolve_top(c).unwrap();
        assert_eq!(w.events.markers().damage(first), 5);
        assert_eq!(w.events.markers().damage(second), 0);
        assert!(w.stack_is_empty());
    });
}

/// REQ-API-002, REQ-DSL-010. CR 118.12a, 701.6a. Both payment
/// choices are real even with a payable nonmana cost.
#[test]
fn req_api_002_counter_unless_paid() {
    use crate::casting::{CastKind, CastRequest, CastState};
    use crate::choice::{ChoiceSession, Status};
    use fineprint_dsl::ability::CostAST;
    let (mut w, source) = world(3, 1);
    own_turn(&mut w);
    let object = GameStartHost::hand(&w, P1)[0];
    let spell = w.put_on_stack(&CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    });
    let mut ctx = environment::context(P2, source);
    ctx.targets.push(Some(Referent::Object(spell)));
    let counter = Instruction::CounterSpell {
        abilities: None,
        destination: None,
        generic_unless: None,
        objects: ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 }),
        unless: Some(vec![CostAST::PayLife {
            amount: ValueExpressionAST::Literal(2),
        }]),
    };
    for pay in [false, true] {
        let mut session =
            ChoiceSession::start(w.clone(), |w, c| w.instruction(c, &ctx, &counter)).unwrap();
        let request = session.pending().unwrap();
        assert_eq!(request.chooser, P1);
        let answer = if pay {
            ChoiceResponse::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            }
        } else {
            ChoiceResponse::DeclineOptionalPayment
        };
        session.submit(request.request_id, answer).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unresolved payment")
        };
        assert_eq!(state.zones.object(spell).is_some(), pay);
        assert_eq!(state.stack_is_empty(), !pay);
        assert_eq!(
            state.player_stat(P1, &PlayerStat::Life),
            Some(if pay { 18 } else { 20 })
        );
    }
}

/// REQ-SUB-001, REQ-DSL-010. CR 111.10. Each mana option carries the
/// full activation cost. Inline literals from keyword expansions work too.
#[test]
fn req_sub_001_live_token_mana_choices() {
    use fineprint_dsl::ability::{AbilityAST, CostAST};
    let (w, source) = world(3, 0);
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, source);
        for (letter, n, tap, sacrifice) in [
            ("a", 5, true, true),
            ("c", 5, false, true),
            ("x", 2, true, false),
        ] {
            w.instruction(
                c,
                &ctx,
                &Instruction::CreatePredefinedToken {
                    kind: letter.into(),
                    count: None,
                },
            )
            .unwrap();
            let token = w.permanents.ids().into_iter().max().unwrap();
            let abilities = &w.face(token).unwrap().abilities;
            assert_eq!(abilities.len(), n);
            for ability in abilities {
                let AbilityAST::Activated(a) = ability else {
                    panic!("expected activation")
                };
                assert_eq!(a.base.is_mana_ability, Some(true));
                assert_eq!(a.cost.contains(&CostAST::TapSource), tap);
                assert_eq!(
                    a.cost
                        .iter()
                        .any(|cost| matches!(cost, CostAST::Sacrifice { .. })),
                    sacrifice
                );
                assert!(
                    matches!(&a.effect[..],[Instruction::NativeEffect(e)] if e.mana_production().is_some())
                );
            }
        }
        let inline=serde_json::from_value(json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],"power":{"LITERAL":1},"toughness":{"LITERAL":2}},"count":{"LITERAL":1}})).unwrap();
        w.instruction(c, &ctx, &inline).unwrap();
        let token = w.permanents.ids().into_iter().max().unwrap();
        let view = w.object(token).unwrap();
        assert_eq!((view.power, view.toughness), (Some(1), Some(2)));
    });
}

/// REQ-LAYER-001, REQ-SUB-001. CR 707.2. The hidden definition of a
/// face-down original cannot contribute its name, cost or abilities.
#[test]
fn req_layer_001_token_copy_face_down_profile() {
    let (mut w, id) = world(3, 0);
    w.permanents.set_face_down(id, true).unwrap();
    let ts = w
        .game
        .stamp_object(id, crate::layers::StampReason::TurnedFaceUpOrDown)
        .unwrap();
    let layer = crate::layers::face_down_effect(
        &crate::layouts::FaceDownProfile::default_2_2(),
        None,
        P1,
        crate::layers::EffectOrigin::Resolved,
        ts,
        id,
    );
    w.game.register_effect(layer, None).unwrap();
    with_choices(w, |w, c| {
        w.instruction(
            c,
            &environment::context(P1, id),
            &Instruction::CreateCopyToken {
                count: None,
                of: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                except: None,
            },
        )
        .unwrap();
        let token = w.permanents.ids().into_iter().find(|t| *t != id).unwrap();
        let view = w.object(token).unwrap();
        assert!(!view.face_down);
        assert!(view.characteristics.names.is_empty());
        assert!(view.characteristics.mana_cost.is_none());
        assert!(view.characteristics.abilities.is_empty());
        assert_eq!((view.power, view.toughness), (Some(2), Some(2)));
    });
}

/// REQ-DSL-010. Replacing an existing link with an empty creation clears it.
#[test]
fn req_dsl_010_link_created_tokens() {
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        let mut ctx = environment::context(P1, id);
        let mut create = Instruction::CreateToken {
            token: fineprint_dsl::effect::TokenSource::Inline(
                [("cardTypes".into(), json!(["Artifact"]))].into(),
            ),
            count: ValueExpressionAST::Literal(2),
            modifiers: Some([("rememberAs".into(), json!("made"))].into()),
            controller: None,
        };
        w.instruction(c, &ctx, &create).unwrap();
        w.install_links(&mut ctx);
        let made: Vec<_> = w
            .permanents
            .ids()
            .into_iter()
            .filter(|&o| o != id)
            .map(Referent::Object)
            .collect();
        assert_eq!(made.len(), 2);
        assert_eq!(ctx.linked["made"], made);
        if let Instruction::CreateToken { count, .. } = &mut create {
            *count = ValueExpressionAST::Literal(0);
        }
        w.instruction(c, &ctx, &create).unwrap();
        w.install_links(&mut ctx);
        assert!(ctx.linked["made"].is_empty());
        w.instruction(
            c,
            &ctx,
            &Instruction::CreateCopyToken {
                count: None,
                of: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
                except: Some([("rememberAs".into(), json!("made"))].into()),
            },
        )
        .unwrap();
        w.install_links(&mut ctx);
        assert_eq!(ctx.linked["made"].len(), 1);
        assert!(!made.contains(&ctx.linked["made"][0]));
    });
}

/// REQ-SUB-001. Predefined activations use the ordinary timing, cost and spend checks.
#[test]
fn req_sub_001_predefined_activation_timing_and_restrictions() {
    use crate::mana::SpendPurpose;
    use fineprint_dsl::ability::{AbilityAST, ActivationTiming, CostAST};
    let (w, id) = world(3, 0);
    with_choices(w, |w, c| {
        for letter in ["e", "s", "v", "h", "w"] {
            w.instruction(
                c,
                &environment::context(P1, id),
                &Instruction::CreatePredefinedToken {
                    kind: letter.into(),
                    count: None,
                },
            )
            .unwrap();
            let token = w.permanents.ids().into_iter().max().unwrap();
            let a = w
                .face(token)
                .unwrap()
                .abilities
                .iter()
                .find_map(|a| {
                    if let AbilityAST::Activated(a) = a {
                        Some(a)
                    } else {
                        None
                    }
                })
                .expect("activated")
                .clone();
            match letter {
                "e" => {
                    assert!(!a.cost.contains(&CostAST::TapSource));
                    assert!(a.effect.len() > 1);
                    assert!(matches!(a.effect.last(), Some(Instruction::Draw { .. })));
                }
                "s" | "v" => {
                    assert_eq!(a.timing, Some(ActivationTiming::Sorcery));
                    assert_eq!(a.targets.unwrap().len(), 1);
                    assert!(a.cost.contains(&CostAST::TapSource));
                }
                _ => {
                    let s = w
                        .mana_sources(P1)
                        .into_iter()
                        .find(|s| s.source == token)
                        .unwrap();
                    let r = &s.outputs[0].restrictions[0];
                    assert!(r.allows(&SpendPurpose::new(["artifact", "spell"])));
                    assert!(r.allows(&SpendPurpose::new(["ability"])));
                    assert!(!r.allows(&SpendPurpose::new(["spell"])));
                    w.activate_mana_ability(P1, token, &a.base.ability_id)
                        .unwrap();
                }
            }
        }
    });
}

/// REQ-SUB-001. An Aura token needs a legal creature and attaches on entry.
#[test]
fn req_sub_001_role_entry_selection_and_layer() {
    for letter in ["j", "k", "m", "n", "p", "q", "r"] {
        let (mut w, id) = world(3, 0);
        face_mut(&mut w, id).card_types = vec!["Land".into()];
        with_choices(w, move |w, c| {
            let create = Instruction::CreatePredefinedToken {
                kind: letter.into(),
                count: None,
            };
            let ctx = environment::context(P1, id);
            w.instruction(c, &ctx, &create).unwrap();
            assert_eq!(w.permanents.ids(), vec![id]);
            let face = face_mut(w, id);
            face.card_types = vec!["Creature".into()];
            face.power = Some(ValueExpressionAST::Literal(2));
            face.toughness = Some(ValueExpressionAST::Literal(2));
            w.instruction(c, &ctx, &create).unwrap();
            let aura = w.permanents.ids().into_iter().find(|o| *o != id).unwrap();
            assert_eq!(
                w.permanents.attached_to(aura),
                Some(crate::permanent::AttachTarget::Permanent(id))
            );
            let n = match letter {
                "j" => 1,
                "r" => 2,
                _ => 3,
            };
            let creature = w.object(id).unwrap();
            assert_eq!(
                (creature.power, creature.toughness),
                (Some(n), Some(n)),
                "{letter}"
            );
        });
    }
}

/// REQ-API-002. The permission follows the actual exiled object and expires at cleanup.
#[test]
fn req_api_002_play_new_exile_until_cleanup() {
    use crate::casting::{CastKind, CastRequest, CastState, Proposal};
    use fineprint_dsl::ability::AbilityAST;
    let (mut w, id) = world(3, 0);
    own_turn(&mut w);
    with_choices(w, |w, c| {
        let top = w.zones.contents(ZoneId::Library(P1))[0];
        face_mut(w, top).card_types = vec!["Land".into()];
        w.instruction(
            c,
            &environment::context(P1, id),
            &Instruction::CreatePredefinedToken {
                kind: "t".into(),
                count: None,
            },
        )
        .unwrap();
        let token = w.permanents.ids().into_iter().max().unwrap();
        let AbilityAST::Activated(a) = &w.face(token).unwrap().abilities[0] else {
            panic!("expected activation")
        };
        let req = CastRequest {
            caster: P1,
            object: token,
            kind: CastKind::Ability {
                ability_id: a.base.ability_id.clone(),
            },
        };
        let stack = w.put_on_stack(&req);
        w.finish_entry(&req, stack, &Proposal::default()).unwrap();
        w.resolve_top(c).unwrap();
        let exiled = w.zones.contents(ZoneId::Exile)[0];
        assert!(w.land_candidates(P1).iter().any(|v| v.object == exiled));
        assert!(!w.land_candidates(P2).iter().any(|v| v.object == exiled));
        w.end_of_turn_cleanup().unwrap();
        assert!(!w.land_candidates(P1).iter().any(|v| v.object == exiled));
    });
}

/// REQ-API-001, REQ-API-002, REQ-TURN-001. CR 113.6b, 602.2a, 734.1.
/// A source in hand remains private on cancellation. Its alternate zone
/// activations are independently gated by owner, zone, and timing.
#[test]
fn req_api_002_activation_from_named_zones() {
    use crate::choice::{ChoiceSession, Status};
    let (mut w, land) = world(2, 1);
    own_turn(&mut w);
    let object = w.zones.contents(ZoneId::Hand(P1))[0];
    let f = face_mut(&mut w, land);
    f.card_types = vec!["Land".into()];
    f.subtypes = vec!["Forest".into()];
    w.permanents.set_tapped(land, false).unwrap();
    w.mana_pool_mut(P1)
        .add(crate::mana::ManaUnit::new(ManaType::Green, land));
    let f = face_mut(&mut w, object);
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind":"ACTIVATED", "abilityId":"use",
            "functionsIn":["HAND","GRAVEYARD","EXILE","COMMAND"],
            "timing":"SORCERY",
            "cost":[{"cost":"PAY_MANA","mana":"{G}"}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]
        }))
        .unwrap(),
    ];
    let action = |object| ChoiceResponse::Activate {
        object,
        ability_id: "use".into(),
    };
    let mut current = object;
    for to in [
        None,
        Some(ZoneKind::Graveyard),
        Some(ZoneKind::Exile),
        Some(ZoneKind::Command),
        Some(ZoneKind::Battlefield),
    ] {
        if let Some(zone) = to {
            current = w
                .move_card(current, zone, None, ZoneChangeCause::Other)
                .unwrap();
        }
        let response = action(current);
        assert!(!w.priority_actions(P2).contains(&response));
        w.game.set_active_player(Some(P2)).unwrap();
        assert!(!w.priority_actions(P1).contains(&response));
        w.game.set_active_player(Some(P1)).unwrap();
        if to == Some(ZoneKind::Battlefield) {
            assert!(!w.priority_actions(P1).contains(&response));
            continue;
        }
        assert!(w.priority_actions(P1).contains(&response));
        for cancel in [true, false] {
            let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.take_action(P1, &response, c);
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let id = session.pending().unwrap().request_id;
            if cancel {
                session
                    .submit(id, ChoiceResponse::CancelAndRollback)
                    .unwrap();
            } else {
                session.submit_default(id).unwrap();
            }
            let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
            let Status::Done { state, .. } = session.status() else {
                panic!("incomplete activation")
            };
            assert_eq!(state.stack_is_empty(), cancel);
            if to.is_none() {
                assert_eq!(
                    state.knowledge().can_identify(&state.zones, P2, current),
                    Ok(!cancel)
                );
            }
            if !cancel {
                assert!(!state.priority_actions(P1).contains(&response));
                let mut resolved = state.clone();
                resolved
                    .resolve_top(&mut ChoiceContext::auto_default())
                    .unwrap();
                assert_eq!(resolved.game.player(P1).unwrap().life(), 22);
            }
        }
    }
}

/// REQ-API-002, REQ-CAST-001. CR 118.12a. Optional payments use
/// the selected half of a hybrid symbol and can still be declined.
#[test]
fn req_api_002_optional_hybrid_payment() {
    use crate::choice::{ChoiceSession, Status};
    use fineprint_dsl::ability::CostAST;
    let (mut w, source) = world(1, 0);
    w.mana_pool_mut(P1)
        .add(crate::mana::ManaUnit::new(ManaType::Blue, source));
    let cost = [CostAST::PayMana {
        mana: fineprint_dsl::mana::ManaCostDSL::parse("{W/U}").unwrap(),
    }];
    for pay in [false, true] {
        let mut session = ChoiceSession::start(w.clone(), |w, c| {
            w.pay_unless_cost(c, P1, &cost, Some(source))
        })
        .unwrap();
        let id = session.pending().unwrap().request_id;
        session
            .submit(
                id,
                ChoiceResponse::ConfigureCosts {
                    alternative: None,
                    additional: vec![],
                    x: None,
                    symbol_options: vec![1],
                    harmonize: None,
                },
            )
            .unwrap();
        let id = session.pending().unwrap().request_id;
        let response = if pay {
            ChoiceResponse::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            }
        } else {
            ChoiceResponse::DeclineOptionalPayment
        };
        session.submit(id, response).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("expected completion")
        };
        assert_eq!(state.mana_pool(P1).is_empty(), pay);
    }
}

/// REQ-API-002, REQ-TURN-001. CR 601.3, 116.2f, 702.48a, 702.62c.
/// A timing grant works without paying offering. An explicit prohibition
/// wins for both the original spell and the suspend special action.
#[test]
fn req_api_002_scoped_timing_and_suspend() {
    use crate::actions::{Legality, explain};
    use fineprint_dsl::mana::ManaCostDSL;
    let (mut w, source) = world(2, 2);
    own_turn(&mut w);
    w.game.set_active_player(Some(P2)).unwrap();
    let hand = w.zones.contents(ZoneId::Hand(P1));
    let object = hand[0];
    for &id in &hand {
        let f = face_mut(&mut w, id);
        f.card_types = vec!["Sorcery".into()];
        f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
        f.abilities = vec![
            serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"delay","keyword":"SUSPEND",
                "params":{"n":2,"cost":{"cost":"PAY_MANA","mana":"{0}"}}
            }))
            .unwrap(),
            serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"sac","keyword":"OFFERING",
                "params":{"quality":{"pred":"IS_CREATURE"}}
            }))
            .unwrap(),
        ];
    }
    face_mut(&mut w, source).card_types = vec!["Artifact".into()];
    let cast = |object| ChoiceResponse::InitiateCast {
        object,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    let suspend = |object| ChoiceResponse::SpecialAction {
        object,
        kind: "SUSPEND".into(),
    };
    assert!(!w.priority_actions(P1).contains(&cast(object)));
    for kind in ["TIMING_PERMISSION", "PROHIBITION"] {
        face_mut(&mut w, source).abilities.push(
            serde_json::from_value(json!({
                "kind":"STATIC","abilityId":kind,"effects":[{
                    "type":"RULE","kind":kind,"action":"CAST","object":object.get(),"zone":"HAND"
                }]
            }))
            .unwrap(),
        );
        w.play.rules = w.live_rules().unwrap();
        let offered = w.priority_actions(P1);
        let allow = kind == "TIMING_PERMISSION";
        for response in [cast(object), suspend(object)] {
            assert_eq!(offered.contains(&response), allow);
            assert_eq!(
                matches!(explain(&w, P1, &response), Legality::Legal { .. }),
                allow
            );
        }
        assert!(!offered.contains(&cast(hand[1])));
        assert!(!offered.contains(&suspend(hand[1])));
        if allow {
            let mut probe = w.clone();
            probe
                .take_action(P1, &cast(object), &mut ChoiceContext::auto_default())
                .unwrap();
            assert!(!probe.stack_is_empty());
            assert!(probe.permanents.get(source).is_some());
        }
    }
}

/// REQ-API-001, REQ-API-002. CR 305.1, 117.1a, 601.3.
/// Static zone grants create real land and spell candidates. A spell on
/// the stack removes the main-phase land play until resolution.
#[test]
fn req_api_002_scoped_zone_grants() {
    use fineprint_dsl::mana::ManaCostDSL;
    let (mut w, source) = world(2, 2);
    own_turn(&mut w);
    let hand = w.zones.contents(ZoneId::Hand(P1));
    let land = w
        .move_card(hand[0], ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    let spell = w
        .move_card(hand[1], ZoneKind::Exile, None, ZoneChangeCause::Other)
        .unwrap();
    face_mut(&mut w, land).card_types = vec!["Land".into()];
    let f = face_mut(&mut w, spell);
    f.card_types = vec!["Instant".into()];
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    let play = ChoiceResponse::PlayLand {
        object: land,
        face_index: 0,
    };
    let cast = ChoiceResponse::InitiateCast {
        object: spell,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    assert!(!w.priority_actions(P1).contains(&play));
    assert!(!w.priority_actions(P1).contains(&cast));
    face_mut(&mut w, source).abilities.push(
        serde_json::from_value(json!({
            "kind":"STATIC","abilityId":"grant","effects":[
                {"type":"RULE","kind":"PLAY_PERMISSION","action":"PLAY_LAND","zone":"GRAVEYARD"},
                {"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"EXILE"}
            ]
        }))
        .unwrap(),
    );
    w.play.rules = w.live_rules().unwrap();
    // CR 702.170d. A timing override affects the independent cast,
    // but the plot permission still needs an empty stack on our main phase.
    w.play.exiled.insert(spell, (P1, 0, "PLOT".into()));
    let plotted = ChoiceResponse::InitiateCast {
        object: spell,
        face_index: 0,
        cast_mode: "PLOT".into(),
    };
    face_mut(&mut w, source).abilities.push(
        serde_json::from_value(json!({
            "kind":"STATIC","abilityId":"flash","effects":[
                {"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST","zone":"EXILE"}
            ]
        }))
        .unwrap(),
    );
    w.play.rules = w.live_rules().unwrap();
    assert!(w.priority_actions(P1).contains(&plotted));
    w.game.set_active_player(Some(P2)).unwrap();
    assert!(!w.priority_actions(P1).contains(&plotted));
    assert!(w.priority_actions(P1).contains(&cast));
    w.game.set_active_player(Some(P1)).unwrap();
    let mut c = ChoiceContext::auto_default();
    assert!(w.priority_actions(P1).contains(&play));
    assert!(w.priority_actions(P1).contains(&cast));
    w.take_action(P1, &cast, &mut c).unwrap();
    assert!(!w.priority_actions(P1).contains(&play));
    w.resolve_top(&mut c).unwrap();
    assert!(w.priority_actions(P1).contains(&play));
    w.take_action(P1, &play, &mut c).unwrap();
    assert_eq!(w.lands_played_this_turn(P1), 1);
}

fn run_for_all(w: &mut World, source: ObjectId, op: serde_json::Value) {
    let i: Instruction = serde_json::from_value(op).expect("instruction");
    let ctx = environment::context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &i)
        .expect("runs");
}

fn mill_each(count: u32) -> serde_json::Value {
    json!({"op":"MILL","player":{"players":"ALL_PLAYERS"},"count":{"LITERAL":count}})
}

/// REQ-EVENT-002, REQ-EVENT-001. CR 603.2c, 603.4, 608.2b. A `batchBy` ability triggers once per
/// player who milled. THAT_PLAYER is the player of its group in the intervening "if", in the
/// target choice and its check on resolution, and in the effect.
#[test]
fn req_event_002_batch_by_player_that_player() {
    for lone in [false, true] {
        let (mut w, source) = world(5, 0);
        own_turn(&mut w);
        let foe = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .expect("enters");
        if lone {
            w.permanents.set_phased_out(foe, true).expect("phases out");
        }
        let theirs = json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY",
            "player":{"ref":"THAT_PLAYER"}});
        face_mut(&mut w, source).abilities.push(
            serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"each",
                "trigger":{"mode":"EVENT","event":{"kind":"MILLED",
                    "batch":"ONE_OR_MORE","batchBy":"PLAYER"}},
                "interveningIf":{"pred":"CONTROLS","player":{"ref":"THAT_PLAYER"},
                    "selector":{"zones":["BATTLEFIELD"]}},
                "targets":[{"slot":0,"min":1,"max":1,"selector":theirs}],
                "effect":[
                    {"op":"LOSE_LIFE","player":{"ref":"THAT_PLAYER"},"amount":{"LITERAL":3}},
                    {"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":0},"action":"TAP"}
                ]
            }))
            .expect("trigger"),
        );
        let mark = w.events.log().len();
        run_for_all(&mut w, source, mill_each(2));
        assert_eq!(w.events.log().len(), mark + 1);
        let players: Vec<_> = w
            .play
            .waiting
            .iter()
            .map(|(t, _)| t.bindings[crate::triggers::BATCH_PLAYER].clone())
            .collect();
        let mut expected = vec![crate::triggers::EventField::Player(P1)];
        if !lone {
            expected.push(crate::triggers::EventField::Player(P2));
        }
        assert_eq!(players, expected);
        let c = &mut ChoiceContext::auto_default();
        w.place_triggers(&[P1, P2], c).expect("place");
        while !w.stack_is_empty() {
            w.resolve_top(c).expect("resolve");
        }
        assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(17));
        assert_eq!(
            w.player_stat(P2, &PlayerStat::Life),
            Some(if lone { 20 } else { 17 })
        );
        assert_eq!(w.permanents.get(foe).unwrap().status().tapped, !lone);
    }
}

/// REQ-EVENT-002. CR 603.2c. The copy of a `batchBy` ability on the stack keeps the player of its
/// group: whoever copies it is offered the permanents of that player as new targets.
#[test]
fn req_event_002_batch_by_player_copy_new_targets() {
    use crate::choice::{ChoicePayload, ChoiceSession, ChoiceTarget, Status};
    let (mut w, source) = world(6, 0);
    own_turn(&mut w);
    let mut enter = |p| {
        let id = w.library(p)[0];
        w.move_card(id, ZoneKind::Battlefield, Some(p), ZoneChangeCause::Other)
            .expect("enters")
    };
    let mine = [source, enter(P1)];
    let theirs = [enter(P2), enter(P2)];
    face_mut(&mut w, source).abilities.push(
        serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"each",
            "trigger":{"mode":"EVENT","event":{"kind":"MILLED",
                "batch":"ONE_OR_MORE","batchBy":"PLAYER"}},
            "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],
                "pred":"CONTROLLED_BY","player":{"ref":"THAT_PLAYER"}}}],
            "effect":[
                {"op":"LOSE_LIFE","player":{"ref":"THAT_PLAYER"},"amount":{"LITERAL":3}},
                {"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":0},"action":"TAP"}
            ]
        }))
        .expect("trigger"),
    );
    run_for_all(&mut w, source, mill_each(1));
    w.place_triggers(&[P1, P2], &mut ChoiceContext::auto_default())
        .expect("place");
    assert_eq!(w.play.stack.len(), 2);
    // The copier is never the player of the group, so its own permanents would be wrong.
    for (player, copier, permanents) in [(P1, P2, mine), (P2, P1, theirs)] {
        let legal = permanents.map(ChoiceTarget::Object);
        let original = w
            .play
            .stack
            .iter()
            .find(|e| legal.contains(&e.targets[0].target))
            .expect("the group's trigger")
            .clone();
        let mut ctx = environment::context(copier, source);
        ctx.targets = vec![Some(Referent::Object(original.id))];
        let copy: Instruction = serde_json::from_value(json!({
            "op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0},"newTargets":true
        }))
        .expect("copy");
        let mut session = ChoiceSession::start(w.clone(), move |w: &mut World, c| {
            w.instruction(c, &ctx, &copy)
        })
        .expect("starts");
        let request = session.pending().expect("new targets").clone();
        assert_eq!(request.chooser, copier);
        let ChoicePayload::ChooseTargets { slots, .. } = &request.payload else {
            panic!("target prompt")
        };
        assert_eq!(slots[0].legal, legal);
        assert_eq!(slots[0].current, [original.targets[0].target]);
        let new = permanents[1];
        assert_ne!(original.targets[0].target, ChoiceTarget::Object(new));
        session
            .submit(
                request.request_id,
                ChoiceResponse::SelectTargets {
                    targets: vec![vec![ChoiceTarget::Object(new)]],
                },
            )
            .expect("legal target");
        let Status::Done { state, .. } = session.status() else {
            panic!("copied")
        };
        let mut after = state.clone();
        assert_eq!(after.play.stack.len(), 3);
        let top = after.play.stack.last().expect("copy");
        assert_eq!(top.controller, copier);
        assert_eq!(top.targets[0].target, ChoiceTarget::Object(new));
        after
            .resolve_top(&mut ChoiceContext::auto_default())
            .expect("resolves");
        assert!(after.permanents.get(new).expect("stays").status().tapped);
        for p in [P1, P2] {
            let life = if p == player { 17 } else { 20 };
            assert_eq!(after.player_stat(p, &PlayerStat::Life), Some(life));
        }
    }
}

/// REQ-EVENT-001. CR 101.3, 614.6. What happens instead of one player's mill can move the card
/// another player would mill in the same batch; that move is then ignored.
#[test]
fn req_event_001_instead_moves_a_card_of_the_same_batch() {
    // Controlled by P1 it replaces the first event, by P2 the last one.
    for (owner, other) in [(P1, P2), (P2, P1)] {
        let (mut w, source) = world(3, 0);
        own_turn(&mut w);
        let fineprint_dsl::ability::AbilityAST::Replacement(rule) = serde_json::from_value(json!({
            "kind":"REPLACEMENT","abilityId":"swap",
            "match":{"event":"ZONE_CHANGE",
                "affected":{"zones":["LIBRARY"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
                "filters":{"to":"GRAVEYARD"}},
            "replaceWith":[{"op":"INSTEAD","instructions":[
                {"op":"MILL","player":{"ref":"EACH_OPPONENT"},"count":{"LITERAL":1}}
            ]}]
        }))
        .expect("replacement") else {
            unreachable!()
        };
        w.play.injected_replacements.push((source, owner, rule));
        run_for_all(&mut w, source, mill_each(1));
        assert_eq!(w.library(owner).len(), 3);
        assert_eq!(w.library(other).len(), 2);
        assert_eq!(w.zones.len(ZoneId::Graveyard(owner)), 0);
        assert_eq!(w.zones.len(ZoneId::Graveyard(other)), 1);
    }
}

/// REQ-EVENT-001, REQ-EVENT-002. CR 702.35a. Two players discard a card with madness in one
/// batch: each card is exiled and its owner's ability triggers.
#[test]
fn req_event_001_madness_for_two_players_at_once() {
    let (mut w, source) = world(3, 1);
    own_turn(&mut w);
    w.move_card(
        w.library(P2)[0],
        ZoneKind::Hand,
        None,
        ZoneChangeCause::Other,
    )
    .expect("hand");
    for p in [P1, P2] {
        let id = GameStartHost::hand(&w, p)[0];
        face_mut(&mut w, id).abilities.push(
            serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"later","keyword":"MADNESS",
                "params":{"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}
            }))
            .expect("keyword"),
        );
    }
    run_for_all(
        &mut w,
        source,
        json!({"op":"DISCARD","player":{"players":"ALL_PLAYERS"},"count":{"LITERAL":1}}),
    );
    assert_eq!(w.zones.contents(ZoneId::Exile).len(), 2);
    let controllers: Vec<_> = w.play.waiting.iter().map(|(t, _)| t.controller).collect();
    assert_eq!(controllers, [P1, P2]);
}

/// REQ-EVENT-001, REQ-DSL-010. CR 701.23i, 303.4f. Each player puts a found card onto the
/// battlefield in one batch, under their own control. An Aura among them is attached to a
/// permanent that is already there, not to one entering at the same time.
#[test]
fn req_event_001_search_onto_battlefield_at_once() {
    let (mut w, host) = world(1, 0);
    own_turn(&mut w);
    face_mut(&mut w, host).card_types = vec!["Land".into()];
    let land = w.library(P1)[0];
    face_mut(&mut w, land).card_types = vec!["Land".into()];
    let aura = w.library(P2)[0];
    let face = face_mut(&mut w, aura);
    face.card_types = vec!["Enchantment".into()];
    face.subtypes = vec!["Aura".into()];
    face.abilities.push(
        serde_json::from_value(json!({
            "kind":"KEYWORD","abilityId":"attach","keyword":"ENCHANT",
            "params":{"object":{"pred":"IS_LAND","zones":["BATTLEFIELD"]}}
        }))
        .expect("keyword"),
    );
    let cards = [land, aura].map(|id| w.zones.object(id).expect("card").card);
    let mark = w.events.log().len();
    run_for_all(
        &mut w,
        host,
        json!({"op":"SEARCH_LIBRARY","player":{"players":"ALL_PLAYERS"},
            "selector":{"zones":["LIBRARY"]},"count":{"LITERAL":1},"toZone":"BATTLEFIELD"}),
    );
    assert_eq!(w.events.log().batches()[mark].events.len(), 2);
    let [land, aura] = cards.map(|card| w.zones.object_of_card(card).expect("entered"));
    assert_eq!(w.permanents.get(land).expect("land").controller(), P1);
    assert_eq!(w.permanents.get(aura).expect("Aura").controller(), P2);
    assert_eq!(
        w.permanents.attached_to(aura),
        Some(crate::permanent::AttachTarget::Permanent(host))
    );
}
