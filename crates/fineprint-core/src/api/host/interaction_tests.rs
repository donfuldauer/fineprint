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
    assert_eq!(w.waterbend_tappers(P1, false), vec![source]);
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
                    up_to: false,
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
            divided: None,
        };
        w.instruction(c, &ctx, &prevent).expect("prevent");
        assert_eq!(w.replacements.len(), 1);
        let exile = Instruction::ExileUntil {
            objects,
            duration: DurationAST::UntilEndOfTurn,
            face_down: None,
            host: None,
        };
        w.instruction(c, &ctx, &exile).expect("exile");
        assert!(w.zones.object(id).is_none());
        let exiled = w.zones.contents(ZoneId::Exile)[0];
        face_mut(w, exiled).card_types = vec!["Land".into()];
        let grant = Instruction::PlayPermissionGrant {
            until_next_grant: None,
            enters_tapped: None,
            only_if: None,
            limit: None,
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

/// REQ-DSL-014. CR 701.70a. The final test consumes the link made
/// earlier in the same macro, including inside an instruction group.
#[test]
fn req_dsl_014_action_recruit_token() {
    for is_land in [true, false] {
        let (mut w, source) = world(2, 0);
        own_turn(&mut w);
        for id in w.zones.contents(ZoneId::Library(P1)) {
            let f = face_mut(&mut w, id);
            f.card_types = vec![if is_land { "Land" } else { "Instant" }.into()];
            f.subtypes.clear();
            f.abilities.clear();
        }
        with_choices(w, move |w, c| {
            let ctx = environment::context(P1, source);
            let action = Instruction::Repeat {
                with_x: None,
                times: ValueExpressionAST::Literal(1),
                body: expanded_action("RECRUIT", json!({})),
            };
            w.instruction(c, &ctx, &action).unwrap();
            assert_eq!(w.zones.contents(ZoneId::Graveyard(P1)).len(), 1);
            assert_eq!(
                w.zones.contents(ZoneId::Battlefield).len(),
                if is_land { 1 } else { 2 }
            );
        });
    }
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
                    then: None,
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
                player: None,
                remember_as: None,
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
                    up_to: false,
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
    check_announced_shares(false);
}

#[test]
fn req_api_002_announced_counters_are_not_redistributed() {
    check_announced_shares(true);
}

fn check_announced_shares(counters: bool) {
    use crate::casting::{CastKind, CastRequest, CastState, Proposal};
    use crate::choice::ChoiceTarget;
    let (mut w, first) = world(3, 1);
    own_turn(&mut w);
    let object = GameStartHost::hand(&w, P1)[0];
    let face = face_mut(&mut w, object);
    face.card_types = vec!["Instant".into()];
    let action = if counters {
        json!({"op":"PUT_COUNTERS","kind":"charge","objects":{"ref":"TARGET","slot":0},"divided":true,"count":{"LITERAL":3}})
    } else {
        json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"TARGET","slot":0},"divided":true,"amount":{"LITERAL":3}})
    };
    face.abilities.push(serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"divide","targets":[{"slot":0,"min":1,"max":2,"selector":{"zones":["BATTLEFIELD"]}}],
        "effect":[action]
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
        if counters {
            assert_eq!(w.events.markers().counter(first, "charge"), 1);
            assert_eq!(w.events.markers().counter(second, "charge"), 0);
        } else {
            assert_eq!(w.events.markers().damage(first), 1);
            assert_eq!(w.events.markers().damage(second), 0);
        }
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
        remember_sources: None,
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

/// REQ-EVENT-001. A fetched land enters tapped, with no separate tap event.
#[test]
fn req_event_001_search_enters_tapped() {
    let (mut w, host) = world(1, 0);
    own_turn(&mut w);
    w.permanents.set_tapped(host, false).expect("untap source");
    let land = w.library(P1)[0];
    face_mut(&mut w, land).card_types = vec!["Land".into()];
    let card = w.zones.object(land).expect("card").card;
    let mark = w.events.log().len();
    run_for_all(
        &mut w,
        host,
        json!({"op":"SEARCH_LIBRARY","player":{"ref":"CONTROLLER"},
        "selector":{"zones":["LIBRARY"]},"count":{"LITERAL":1},"toZone":"BATTLEFIELD","tapped":true}),
    );
    let entered = w.zones.object_of_card(card).expect("entered");
    assert!(w.permanents.get(entered).expect("land").status().tapped);
    assert!(!w.permanents.get(host).expect("source").status().tapped);
    assert_eq!(w.events.log().len(), mark + 1);
    let events = &w.events.log().batches()[mark];

    assert_eq!(events.events.len(), 1);
    assert!(matches!(
        events.events[0].outcome,
        crate::events::Outcome::ZoneChange(_)
    ));
}

/// REQ-DSL-010. Only the remembered cards that made it into exile can
/// actually be played. Surviving an opponent's cleanup matters as well.
#[test]
fn req_dsl_010_library_permission() {
    let (mut w, source) = world(4, 0);
    own_turn(&mut w);
    let old = w.library(P2)[0];
    let outside = w
        .move_card(old, ZoneKind::Exile, None, ZoneChangeCause::Other)
        .unwrap();
    let before = w.library(P1);
    for &id in &before {
        face_mut(&mut w, id).card_types = vec!["Land".into()];
    }
    let key = "action.impulse.exiled.0";
    let remembered = json!({"ref":"REMEMBERED","key":key});
    run_for_all(
        &mut w,
        source,
        json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":{
        "zones":["LIBRARY"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"},
        "ordering":{"by":"ZONE_POSITION","direction":"ASC"},"count":{"LITERAL":2}}}),
    );
    run_for_all(
        &mut w,
        source,
        json!({"op":"MOVE","objects":remembered,"toZone":"EXILE"}),
    );
    assert_eq!(w.library(P1), before[2..]);
    assert_eq!(w.zones.contents(ZoneId::Exile).len(), 3);
    run_for_all(
        &mut w,
        source,
        json!({"op":"PLAY_PERMISSION_GRANT",
        "objects":{"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key},
        "who":{"ref":"CONTROLLER"},"duration":{"kind":"UNTIL_END_OF_YOUR_NEXT_TURN"}}),
    );
    let grants = &w.play.hooks.grants;
    assert_eq!(grants.len(), 2);
    for (permission, _) in grants {
        assert_ne!(permission.object, outside);
        assert_eq!(permission.who, P1);
        assert!(
            w.land_candidates(P1)
                .iter()
                .any(|land| land.object == permission.object)
        );
        assert!(
            !w.land_candidates(P2)
                .iter()
                .any(|land| land.object == permission.object)
        );
    }
    w.end_of_turn_cleanup().unwrap();
    assert_eq!(w.play.hooks.grants.len(), 2);
    w.game.set_turn_number(2);
    w.game.set_active_player(Some(P2)).unwrap();
    w.begin_turn(P2).unwrap();
    w.end_of_turn_cleanup().unwrap();
    assert_eq!(w.play.hooks.grants.len(), 2);
    w.game.set_turn_number(3);
    w.game.set_active_player(Some(P1)).unwrap();
    w.begin_turn(P1).unwrap();
    w.end_of_turn_cleanup().unwrap();
    assert!(w.play.hooks.grants.is_empty());
    assert!(super::host_tests::faults(&w).is_empty());
}

/// REQ-CORE-004, REQ-DSL-010. A public pick does not reveal the other
/// candidates. The random bottom block mentions only cards left in the group.
#[test]
fn req_dsl_010_library_pick_and_rest() {
    let (mut w, source) = world(7, 0);
    own_turn(&mut w);
    let top = w.library(P1);
    for (index, &id) in top.iter().enumerate() {
        face_mut(&mut w, id).card_types = vec![
            if index == 2 || index == 5 {
                "Artifact"
            } else {
                "Land"
            }
            .into(),
        ];
    }
    let wanted = w.zones.object(top[2]).unwrap().card;
    let key = "library.0";
    let seen = json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key});
    run_for_all(
        &mut w,
        source,
        json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":{
        "zones":["LIBRARY"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"},
        "ordering":{"by":"ZONE_POSITION","direction":"ASC"},"count":{"LITERAL":4}}}),
    );
    run_for_all(
        &mut w,
        source,
        json!({"op":"LOOK_AT","objects":seen,"player":{"ref":"CONTROLLER"}}),
    );
    for (index, &id) in top.iter().enumerate() {
        assert_eq!(w.knowledge().can_identify(&w.zones, P1, id), Ok(index < 4));
        assert_eq!(w.knowledge().can_identify(&w.zones, P2, id), Ok(false));
    }
    run_for_all(
        &mut w,
        source,
        json!({"op":"MOVE","toZone":"HAND","objects":{
        "zones":["LIBRARY"],"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":"REMEMBERED","key":key},{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}]},
        "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"min":{"LITERAL":1},
        "max":{"LITERAL":1},"hidden":true,"revealTo":{"players":"ALL_PLAYERS"}}}),
    );
    let hand = w.zones.contents(ZoneId::Hand(P1));
    assert_eq!(hand.len(), 1);
    assert_eq!(w.zones.object(hand[0]).unwrap().card, wanted);
    assert_eq!(w.knowledge().can_identify(&w.zones, P2, hand[0]), Ok(true));
    let random = json!({"op":"MOVE","objects":seen,"toZone":"LIBRARY","position":"BOTTOM",
        "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"random":true,"hidden":true}});
    let mut again = w.clone();
    run_for_all(&mut w, source, random.clone());
    run_for_all(&mut again, source, random);
    assert_eq!(w.library(P1), again.library(P1));
    assert_eq!(w.library(P1)[..3], top[4..]);
    for id in w.library(P1) {
        assert_eq!(w.knowledge().can_identify(&w.zones, P2, id), Ok(false));
    }
    assert!(super::host_tests::faults(&w).is_empty());
}

/// REQ-EVENT-002, REQ-DSL-010. A delayed return keeps exactly the new objects
/// created by the move, even for a group and if another card is exiled later.
#[test]
fn req_dsl_010_reentry_group_tracks_one_incarnation() {
    for delayed in [false, true] {
        let (mut w, source) = world(5, 0);
        own_turn(&mut w);
        let mut ctx = environment::context(P1, source);
        let moved = [P1, P2].map(|p| {
            let id = w
                .move_card(
                    w.library(p)[0],
                    ZoneKind::Battlefield,
                    Some(P2),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            ctx.add_target(0, Referent::Object(id));
            w.zones.object(id).unwrap().card
        });
        let c = &mut ChoiceContext::auto_default();
        let key = "action.reentry.exiled.1";
        let remembered = json!({"ref":"REMEMBERED","key":key});
        let mut back =
            json!({"op":"MOVE","objects":remembered,"toZone":"BATTLEFIELD","tapped":true});
        if delayed {
            back["objects"] = json!({"ref":"BOUND","var":"$returning"});
            back = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},
                "captures":{"$returning":{"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key}},
                "effect":[back]});
        }
        for op in [
            json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":{"ref":"TARGET","slot":0}}),
            json!({"op":"MOVE","objects":remembered,"toZone":"EXILE"}),
            back,
        ] {
            w.instruction(c, &ctx, &serde_json::from_value(op).unwrap())
                .unwrap();
        }
        if delayed {
            assert_eq!(w.zones.contents(ZoneId::Exile).len(), 2);
            let first = w.zones.object_of_card(moved[1]).unwrap();
            let hand = w
                .move_card(first, ZoneKind::Hand, None, ZoneChangeCause::Other)
                .unwrap();
            let again = w
                .move_card(hand, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap();
            w.begin_phase(Phase::Ending).unwrap();
            w.begin_step(Step::End).unwrap();
            // CR 603.7. The normal turn driver notifies duration and
            // phase listeners after publishing the step-begins event.
            w.expire_effects(ExpiryPoint::BeginStep(Step::End)).unwrap();
            assert!(w.play.hooks.flow.delayed.is_empty());
            w.place_triggers(&[P1, P2], c).unwrap();
            assert_eq!(w.play.stack.len(), 1);
            w.resolve_top(c).unwrap();
            assert_eq!(w.zones.contents(ZoneId::Exile), [again]);
        } else {
            assert!(w.zones.contents(ZoneId::Exile).is_empty());
        }
        let returned = w.zones.object_of_card(moved[0]).unwrap();
        let object = w.zones.object(returned).unwrap();
        assert_eq!(object.owner, P1);
        assert_eq!(object.controller, P1);
        assert!(w.permanents.get(returned).unwrap().status().tapped);
        assert!(super::host_tests::faults(&w).is_empty());
    }
}

/// REQ-DSL-006. The previous controller and owner may be different.
/// The follow-up instruction can still ask for either after destruction.
#[test]
fn req_dsl_006_related_players_after_departure() {
    let (mut w, source) = world(3, 0);
    own_turn(&mut w);
    let obj = w
        .move_card(
            w.library(P1)[0],
            ZoneKind::Battlefield,
            Some(P2),
            ZoneChangeCause::Other,
        )
        .unwrap();
    let mut ctx = environment::context(P1, source);
    ctx.add_target(0, Referent::Object(obj));
    let target = json!({"ref":"TARGET","slot":0});
    for op in [
        json!({"op":"DESTROY","objects":target}),
        json!({"op":"LOSE_LIFE","player":{"ref":"CONTROLLER_OF","of":target},"amount":{"LITERAL":4}}),
        json!({"op":"GAIN_LIFE","player":{"ref":"OWNER_OF","of":target},"amount":{"LITERAL":2}}),
    ] {
        w.instruction(
            &mut ChoiceContext::auto_default(),
            &ctx,
            &serde_json::from_value(op).unwrap(),
        )
        .unwrap();
    }
    assert!(w.zones.object(obj).is_none());
    assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(22));
    assert_eq!(w.player_stat(P2, &PlayerStat::Life), Some(16));
}

/// REQ-DSL-010, REQ-EVENT-002. CR 120.8, 614.6, 700.4.
/// Recorded damage from another instruction, prevention and damage to a
/// player cannot mark an unrelated permanent. The type is live at death.
#[test]
fn req_dsl_010_follow_damage_tracks_only_actual_recipients() {
    for (mode, exile) in [
        ("actual", true),
        ("zero", false),
        ("prevented", false),
        ("player", false),
        ("cleanup", false),
        ("noncreature", false),
        ("permanent", true),
    ] {
        let (mut w, source) = world(2, 0);
        own_turn(&mut w);
        let target = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        face_mut(&mut w, target).card_types = vec!["Creature".into()];
        let mut ctx = environment::context(P1, source);
        ctx.add_target(0, Referent::Object(target));
        let mut choices = ChoiceContext::auto_default();
        let hit = json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"TARGET","slot":0},"amount":{"LITERAL":1}});
        w.instruction(
            &mut choices,
            &ctx,
            &serde_json::from_value(hit.clone()).unwrap(),
        )
        .unwrap();
        if mode == "prevented" {
            face_mut(&mut w, target).abilities.push(
                serde_json::from_value(json!({
                    "kind":"REPLACEMENT","abilityId":"test.prevent",
                    "match":{"event":"DAMAGE_DEALT","affected":{"ref":"SELF"}},
                    "replaceWith":[{"op":"PREVENT"}]
                }))
                .unwrap(),
            );
        }
        let mut damage = hit;
        if mode == "zero" {
            damage["amount"]["LITERAL"] = json!(0);
        }
        if mode == "player" {
            damage["recipients"] = json!({"ref":"EACH_OPPONENT"});
        }
        let action = if mode == "permanent" {
            "EXILE_IF_DIES"
        } else {
            "EXILE_IF_CREATURE_DIES"
        };
        let follow:Instruction=serde_json::from_value(json!({"op":"FOLLOW_DAMAGE","bind":"$dealt","body":[damage,
            {"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[{"type":"RULE","kind":"ZONE_RULE","action":action,"objects":{"ref":"BOUND","var":"$dealt"}}]}
        ]})).unwrap();
        w.instruction(&mut choices, &ctx, &follow).unwrap();
        if mode == "cleanup" {
            w.end_of_turn_cleanup().unwrap();
        }
        if matches!(mode, "noncreature" | "permanent") {
            face_mut(&mut w, target).card_types = vec!["Artifact".into()];
        }
        let destroy =
            serde_json::from_value(json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}))
                .unwrap();
        w.instruction(&mut choices, &ctx, &destroy).unwrap();
        assert_eq!(
            w.zones.contents(ZoneId::Exile).len(),
            usize::from(exile),
            "{mode}"
        );
        assert_eq!(
            w.zones.contents(ZoneId::Graveyard(P2)).len(),
            usize::from(!exile),
            "{mode}"
        );
    }
}

#[test]
fn req_dsl_010_departure_replacement_stays_with_the_permanent() {
    let (mut root, source) = world(2, 0);
    own_turn(&mut root);
    let other = root
        .move_card(
            root.library(P2)[0],
            ZoneKind::Battlefield,
            Some(P2),
            ZoneChangeCause::Other,
        )
        .unwrap();
    let mut ctx = environment::context(P1, source);
    ctx.add_target(0, Referent::Object(other));
    let effect=serde_json::from_value(json!({
        "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
        "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"EXILE_IF_LEAVES","objects":{"ref":"TARGET","slot":0}}]
    })).unwrap();
    root.instruction(&mut ChoiceContext::auto_default(), &ctx, &effect)
        .unwrap();
    root.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    root.permanents
        .set_controller(other, P1, root.turn_number())
        .unwrap();
    root.end_of_turn_cleanup().unwrap();
    for destination in ["HAND", "EXILE", "GRAVEYARD"] {
        let mut w = root.clone();
        let mut choices = ChoiceContext::auto_default();
        let move_to = |to| {
            serde_json::from_value(json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":to}))
                .unwrap()
        };
        w.instruction(
            &mut choices,
            &environment::context(P1, other),
            &move_to(destination),
        )
        .unwrap();
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), 1, "{destination}");
        let exiled = w.zones.contents(ZoneId::Exile)[0];
        let returned = w
            .move_card(
                exiled,
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.instruction(
            &mut choices,
            &environment::context(P2, returned),
            &move_to("HAND"),
        )
        .unwrap();
        assert_eq!(w.zones.contents(ZoneId::Exile).len(), 0);
        assert_eq!(w.zones.contents(ZoneId::Hand(P2)).len(), 1);
    }
}

#[test]
fn req_dsl_010_exile_on_death_lasts_only_this_turn_and_incarnation() {
    let (mut root, source) = world(2, 0);
    own_turn(&mut root);
    let other = root
        .move_card(
            root.library(P2)[0],
            ZoneKind::Battlefield,
            Some(P2),
            ZoneChangeCause::Other,
        )
        .unwrap();
    let mut ctx = environment::context(P1, source);
    ctx.add_target(0, Referent::Object(other));
    let effect = serde_json::from_value(json!({
        "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"EXILE_IF_DIES",
                    "objects":{"ref":"TARGET","slot":0}}]
    }))
    .unwrap();
    root.instruction(&mut ChoiceContext::auto_default(), &ctx, &effect)
        .unwrap();
    root.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    root.permanents
        .set_controller(other, P1, root.turn_number())
        .unwrap();
    for mode in ["live", "cleanup", "returned"] {
        let mut w = root.clone();
        if mode == "cleanup" {
            w.end_of_turn_cleanup().unwrap();
        }
        let target = if mode == "returned" {
            let moved = w
                .move_card(other, ZoneKind::Hand, None, ZoneChangeCause::Other)
                .unwrap();
            w.move_card(
                moved,
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap()
        } else {
            other
        };
        let op = serde_json::from_value(json!({"op":"DESTROY","objects":{"ref":"SELF"}})).unwrap();
        w.instruction(
            &mut ChoiceContext::auto_default(),
            &environment::context(P1, target),
            &op,
        )
        .unwrap();
        let dest = if mode == "live" {
            ZoneId::Exile
        } else {
            ZoneId::Graveyard(P2)
        };
        assert_eq!(w.zones.contents(dest).len(), 1, "{mode}");
    }
}

/// REQ-DSL-010. CR 611.2a. Scope is fixed when the ability resolves.
/// A newly arrived permanent does not inherit the one-step restriction.
#[test]
fn req_dsl_010_next_untap_target_player_is_fixed() {
    let (mut w, source) = world(4, 0);
    own_turn(&mut w);
    let mut ctx = environment::context(P1, source);
    ctx.add_target(0, Referent::Player(P2));
    let rule = serde_json::from_value(json!({
        "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
        "effects":[{"type":"RULE","kind":"UNTAP_RULE","nextUntap":{"ref":"TARGET","slot":0},
        "objects":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"CONTROLLED_BY","player":{"ref":"TARGET","slot":0}}]},"untaps":false}]
    }))
    .unwrap();
    let mut c = ChoiceContext::auto_default();
    let mut arrived = vec![];
    for _ in 0..2 {
        let object = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.permanents.set_tapped(object, true).unwrap();
        if arrived.is_empty() {
            w.instruction(&mut c, &ctx, &rule).unwrap();
        }
        arrived.push(object);
    }
    assert_eq!(w.untap_options(P2).forced, [arrived[1]]);
    w.permanents
        .set_controller(arrived[0], P1, w.turn_number())
        .unwrap();
    assert!(w.untap_options(P1).forced.contains(&arrived[0]));
    w.clear_untap_restrictions(P2).unwrap();
    w.permanents
        .set_controller(arrived[0], P2, w.turn_number())
        .unwrap();
    assert!(w.untap_options(P2).forced.contains(&arrived[0]));
    assert!(super::host_tests::faults(&w).is_empty());
}

/// REQ-DSL-010. A restriction expires once per affected player, including
/// on an empty untap step. Ordinary untaps and exertion are independent.
#[test]
fn req_dsl_010_next_untap_restriction() {
    let (mut w, source) = world(4, 0);
    own_turn(&mut w);
    let other = w
        .move_card(
            w.library(P2)[0],
            ZoneKind::Battlefield,
            Some(P2),
            ZoneChangeCause::Other,
        )
        .unwrap();
    w.permanents.set_tapped(other, true).unwrap();
    let mut ctx = environment::context(P1, source);
    for id in [source, other] {
        ctx.add_target(0, Referent::Object(id));
    }
    let rule = |whose| {
        serde_json::from_value(json!({
            "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
            "effects":[{"type":"RULE","kind":"UNTAP_RULE","nextUntap":whose,
            "objects":{"ref":"TARGET","slot":0},"untaps":false}]
        }))
        .unwrap()
    };
    let mut c = ChoiceContext::auto_default();
    for _ in 0..2 {
        w.instruction(&mut c, &ctx, &rule("OBJECT_CONTROLLER"))
            .unwrap();
    }
    assert!(w.untap_options(P1).forced.is_empty());
    assert!(w.untap_options(P2).forced.is_empty());
    run_for_all(
        &mut w,
        source,
        json!({"op":"TAP_OR_UNTAP","objects":{"ref":"SELF"},"action":"UNTAP"}),
    );
    assert!(!w.permanents.get(source).unwrap().status().tapped);
    w.expire_effects(ExpiryPoint::EndStep(Step::Untap)).unwrap();
    w.permanents.set_tapped(source, true).unwrap();
    assert_eq!(w.untap_options(P1).forced, [source]);
    assert!(w.untap_options(P2).forced.is_empty());
    w.untap(P2, &[], &mut c).unwrap();
    assert_eq!(w.untap_options(P2).forced, [other]);
    w.instruction(&mut c, &ctx, &rule("CONTROLLER")).unwrap();
    assert!(w.untap_options(P1).forced.is_empty());
    assert_eq!(w.untap_options(P2).forced, [other]);
    // CR 109.5, 611.2a. "Your next" follows the original controller.
    // A prohibition keyed to the permanent follows a controller change.
    let mut switched = w.clone();
    switched
        .permanents
        .set_controller(source, P2, switched.turn_number())
        .unwrap();
    assert!(switched.untap_options(P2).forced.contains(&source));
    switched
        .instruction(&mut c, &ctx, &rule("OBJECT_CONTROLLER"))
        .unwrap();
    switched.clear_untap_restrictions(P1).unwrap();
    assert!(switched.untap_options(P2).forced.is_empty());
    switched.clear_untap_restrictions(P2).unwrap();
    assert!(switched.untap_options(P2).forced.contains(&source));
    assert!(super::host_tests::faults(&w).is_empty());
    w.instruction(&mut c, &ctx, &rule("UNKNOWN")).unwrap();
    assert!(matches!(super::host_tests::faults(&w).as_slice(),
        [(kind,_)] if kind==crate::loops::DEFINITION_ERROR));
    assert_eq!(w.untap_options(P2).forced, [other]);
}

/// REQ-ING-009, REQ-EVENT-002. Equal printed link names on two objects
/// stay independent. Repeated activations accumulate successful exiles.
/// A card which moved away and back to exile has a different identity.
#[test]
fn req_event_002_linked_exile_per_source() {
    let (mut w, first) = world(6, 0);
    own_turn(&mut w);
    let second = w
        .move_card(
            w.library(P1)[0],
            ZoneKind::Battlefield,
            Some(P1),
            ZoneChangeCause::Other,
        )
        .unwrap();
    let link = "action.linked.exiled.f0a1";
    let selection = "action.linked.selection.f0a1";
    for source in [first, second] {
        face_mut(&mut w,source).abilities=vec![serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"departure","linkIds":[link],
            "trigger":{"mode":"EVENT","event":{"kind":"LEAVES_BATTLEFIELD","subject":{"ref":"SELF"}}},
            "effect":[{"op":"MOVE","objects":{"ref":"LINKED","linkId":link},"toZone":"HAND"}]
        })).unwrap()];
    }
    let mut c = ChoiceContext::auto_default();
    let mut cards = vec![];
    for source in [first, second, first, first] {
        let target = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        let mut ctx = environment::context(P1, source);
        ctx.add_target(0, Referent::Object(target));
        cards.push(w.zones.object(target).unwrap().card);
        for op in [
            json!({"op":"REMEMBER","key":selection,"into":"MEMORY","objects":{"ref":"TARGET","slot":0}}),
            json!({"op":"MOVE","objects":{"ref":"REMEMBERED","key":selection},"toZone":"EXILE"}),
        ] {
            w.instruction(&mut c, &ctx, &serde_json::from_value(op).unwrap())
                .unwrap();
        }
    }
    assert_eq!(w.zones.contents(ZoneId::Exile).len(), 4);
    let again = w.zones.object_of_card(cards[3]).unwrap();
    let moved = w
        .move_card(again, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    let again = w
        .move_card(moved, ZoneKind::Exile, None, ZoneChangeCause::Other)
        .unwrap();
    let mut replay = w.clone();
    for state in [&mut w, &mut replay] {
        for (source, n) in [(first, 2), (second, 3)] {
            state
                .move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            state.place_triggers(&[P1, P2], &mut c).unwrap();
            assert_eq!(state.play.stack.len(), 1);
            state.resolve_top(&mut c).unwrap();
            assert_eq!(state.zones.contents(ZoneId::Hand(P2)).len(), n);
            if source == first {
                let untouched = state.zones.object_of_card(cards[1]).unwrap();
                assert_eq!(state.zones.object(untouched).unwrap().zone, ZoneId::Exile);
            }
        }
        assert_eq!(state.zones.contents(ZoneId::Exile), [again]);
        assert!(super::host_tests::faults(state).is_empty());
    }
    assert_eq!(w.state_hash(), replay.state_hash());
}

#[test]
fn req_dsl_010_resolution_return_and_owner_shuffle() {
    use crate::choice::{ChoiceSession, Status};
    let (mut w, source) = world(6, 0);
    own_turn(&mut w);
    let other = w
        .move_card(
            w.library(P2)[0],
            ZoneKind::Battlefield,
            Some(P1),
            ZoneChangeCause::Other,
        )
        .unwrap();
    let mut ctx = environment::context(P1, source);
    let choose:Instruction=serde_json::from_value(json!({"op":"MOVE","toZone":"HAND",
        "objects":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]},
        "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"min":{"LITERAL":1},"max":{"LITERAL":1}}
    })).unwrap();
    let mut session =
        ChoiceSession::start(w.clone(), |state: &mut World, c: &mut ChoiceContext<'_>| {
            state.instruction(c, &ctx, &choose)
        })
        .unwrap();
    let pending = session.pending().unwrap();
    assert_eq!(pending.chooser, P1);
    session
        .submit(
            pending.request_id,
            ChoiceResponse::SubmitObjectSelection {
                objects: vec![other],
            },
        )
        .unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected further choice")
    };
    assert_eq!(state.zones.contents(ZoneId::Hand(P2)).len(), 1);
    assert!(state.permanents.get(source).is_some());
    drop(session);

    ctx.add_target(0, Referent::Object(other));
    let target = json!({"ref":"TARGET","slot":0});
    let mut c = ChoiceContext::auto_default();
    let mut explicit = w.clone();
    for (state, who) in [
        (&mut w, json!({"ref":"OWNER_OF","of":target})),
        (&mut explicit, json!({"ref":"EACH_OPPONENT"})),
    ] {
        for op in [
            json!({"op":"MOVE","objects":target,"toZone":"LIBRARY","position":"TOP"}),
            json!({"op":"SHUFFLE","player":who}),
        ] {
            state
                .instruction(&mut c, &ctx, &serde_json::from_value(op).unwrap())
                .unwrap();
        }
        assert_eq!(state.library(P2).len(), 6);
    }
    assert_eq!(w.library(P2), explicit.library(P2));
    assert_eq!(w.state_hash(), explicit.state_hash());
}

/// REQ-CAST-001, REQ-EVENT-002. CR 404.1, 601.2c. Another player's
/// graveyard remains a legal option, independent of previous choices.
#[test]
fn req_cast_001_single_graveyard_partition() {
    use crate::choice::ChoiceTarget;
    let (mut w, source) = world(5, 0);
    own_turn(&mut w);
    let targets = [P1, P2, P1, P2].map(|p| {
        let object = w
            .move_card(
                w.library(p)[0],
                ZoneKind::Graveyard,
                None,
                ZoneChangeCause::Other,
            )
            .unwrap();
        ChoiceTarget::Object(object)
    });
    let slot = serde_json::from_value(
        json!({"slot":0,"min":2,"max":2,"selector":{"zones":["GRAVEYARD"]},"singleGraveyard":true}),
    )
    .unwrap();
    let candidates = w.candidates(&environment::context(P1, source), &slot);
    assert_eq!(candidates.len(), 4);
    let groups = w.target_partitions(&slot, &candidates);
    assert_eq!(groups.len(), 2);
    for pair in [[0, 2], [1, 3]] {
        assert!(
            groups
                .iter()
                .any(|group| pair.iter().all(|&i| group.contains(&targets[i])))
        );
    }
}

/// REQ-DSL-010, REQ-CAST-002. CR 113.9, 115.5, 405.4, 701.6a.
#[test]
fn req_dsl_010_counter_stack_ability_retains_source() {
    use crate::choice::ChoiceTarget;
    use crate::resolve::{EntryKind, StackEntry};
    use fineprint_dsl::ability::TargetSlotAST;
    let (mut w, source) = world(3, 1);
    own_turn(&mut w);
    let id = w.ids.issue().unwrap();
    w.play.stack.push(StackEntry {
        id,
        source: Some(source),
        owner: P1,
        controller: P1,
        kind: EntryKind::Activated,
        targets: vec![],
        instructions: vec![],
        has_intervening_if: false,
    });
    let mut ctx = environment::context(P2, source);
    ctx.add_target(0, Referent::Object(id));
    for (kind, by, legal) in [
        ("ACTIVATED", "EACH_OPPONENT", true),
        ("ACTIVATED", "CONTROLLER", false),
        ("TRIGGERED", "EACH_OPPONENT", false),
        ("ABILITY", "EACH_OPPONENT", true),
        ("SPELL_OR_ABILITY", "EACH_OPPONENT", true),
        ("SPELL", "EACH_OPPONENT", false),
    ] {
        let slot: TargetSlotAST = serde_json::from_value(json!({
            "slot":0,"selector":{"zones":["STACK"],"pred":"CONTROLLED_BY","player":{"ref":by}},
            "min":1,"max":1,"stackKind":kind,
        }))
        .unwrap();
        assert_eq!(
            w.candidates(&ctx, &slot)
                .contains(&ChoiceTarget::Object(id)),
            legal,
            "{kind} {by}"
        );
    }
    with_choices(w, |w, c| {
        for allowed in [false, true] {
            let effect:Instruction=serde_json::from_value(json!({"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0},"abilities":allowed})).unwrap();
            w.instruction(c, &ctx, &effect).unwrap();
            assert_eq!(w.stack_is_empty(), allowed);
            assert!(w.permanents.get(source).is_some());
            assert!(w.zones.contents(ZoneId::Graveyard(P1)).is_empty());
        }
    });
}

/// REQ-DSL-010, REQ-CAST-002. CR 400.3, 701.6a.
#[test]
fn req_dsl_010_counter_redirect_avoids_graveyard() {
    use crate::casting::{CastKind, CastRequest, CastState};
    let (mut w, source) = world(4, 1);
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
    ctx.add_target(0, Referent::Object(spell));
    for (kind, zone) in [
        ("EXILE", ZoneId::Exile),
        ("HAND", ZoneId::Hand(P1)),
        ("LIBRARY_TOP", ZoneId::Library(P1)),
        ("LIBRARY_BOTTOM", ZoneId::Library(P1)),
    ] {
        let effect: Instruction = serde_json::from_value(
            json!({"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0},"destination":kind}),
        )
        .unwrap();
        with_choices(w.clone(), |w, c| {
            let before = w.zones.contents(zone);
            w.instruction(c, &ctx, &effect).unwrap();
            assert!(w.stack_is_empty());
            assert!(w.zones.contents(ZoneId::Graveyard(P1)).is_empty());
            let after = w.zones.contents(zone);
            assert_eq!(after.len(), before.len() + 1);
            if kind == "LIBRARY_BOTTOM" {
                assert_eq!(&after[..before.len()], before.as_slice())
            }
            if kind == "LIBRARY_TOP" {
                assert_eq!(&after[1..], before.as_slice())
            }
        });
    }
}

/// REQ-DSL-014, REQ-EVENT-002. CR 201.2a, 701.23b, 702.124j.
/// The target decides and searches their own library even in a duel.
#[test]
fn req_event_002_named_partner_search_is_optional() {
    use crate::choice::{ChoiceSession, Status};
    use fineprint_dsl::ability::AbilityAST;
    let (mut w, source) = world(3, 0);
    own_turn(&mut w);
    let card = w.library(P2)[1];
    let wrong = w.library(P2)[0];
    face_mut(&mut w, card).name = "Synthetic Unit, Lead".into();
    face_mut(&mut w, source).abilities = vec![
        serde_json::from_value::<AbilityAST>(json!({
            "kind":"KEYWORD","abilityId":"test.pair","keyword":"PARTNER_WITH",
            "params":{"with":"Synthetic Unit, Lead"}
        }))
        .unwrap(),
    ];
    let a = w.triggered(source, "test.pair").expect("partner trigger");
    assert_eq!(a.targets.as_ref().unwrap()[0].min, 1);
    let mut ctx = environment::context(P1, source);
    ctx.add_target(0, Referent::Player(P2));
    for yes in [false, true] {
        let mut session =
            ChoiceSession::start(w.clone(), |w, c| w.instruction(c, &ctx, &a.effect[0])).unwrap();
        let req = session.pending().expect("search permission");
        assert_eq!(req.chooser, P2);
        session
            .submit(
                req.request_id,
                if yes {
                    ChoiceResponse::Yes
                } else {
                    ChoiceResponse::No
                },
            )
            .unwrap();
        if yes {
            let req = session.pending().expect("search selection");
            assert_eq!(req.chooser, P2);
            let id = req.request_id;
            assert!(
                session
                    .submit(
                        id,
                        ChoiceResponse::SubmitObjectSelection {
                            objects: vec![wrong]
                        }
                    )
                    .is_err()
            );
            session
                .submit(
                    id,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: vec![card],
                    },
                )
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected extra input")
        };
        assert_eq!(state.library(P2).len(), 3 - usize::from(yes));
        assert_eq!(
            state.zones.contents(ZoneId::Hand(P2)).len(),
            usize::from(yes)
        );
        assert_eq!(state.library(P1), w.library(P1));
    }
}

/// REQ-LAYER-001, REQ-DSL-010. CR 205.1, 611.2c, 613.1d-g, 613.4b.
#[test]
fn req_layer_001_temporary_form_expires_as_one_effect() {
    use fineprint_dsl::card::ColorBitmask;
    use std::collections::BTreeSet;
    let (mut w, id) = world(2, 0);
    let f = face_mut(&mut w, id);
    f.card_types = vec!["Creature".into(), "Land".into()];
    f.subtypes = vec!["Forest".into(), "Elf".into()];
    f.color_indicator = Some(ColorBitmask::GREEN);
    let original = w.object(id).unwrap();
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        let op:Instruction=serde_json::from_value(json!({
            "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[
             {"type":"CHAR","layer":"6","affected":{"ref":"SELF"},"modification":{"op":"REMOVE_ALL_ABILITIES"}},
             {"type":"CHAR","layer":"7b","affected":{"ref":"SELF"},"modification":{"op":"SET_BASE_PT","power":4,"toughness":3}},
             {"type":"CHAR","layer":"4","affected":{"ref":"SELF"},"modification":{"op":"SET_TYPES","subtypes":["Frog"]}},
             {"type":"CHAR","layer":"5","affected":{"ref":"SELF"},"modification":{"op":"ADD_COLORS","colors":["U"]}}
            ]
        })).unwrap();
        w.instruction(c, &ctx, &op).unwrap();
        let live = w.object(id).unwrap();
        assert_eq!((live.power, live.toughness), (Some(4), Some(3)));
        assert!(live.characteristics.abilities.is_empty());
        assert_eq!(
            live.characteristics.subtypes,
            BTreeSet::from(["Forest".to_string(), "Frog".to_string()])
        );
        assert_eq!(
            live.characteristics.colors.bits(),
            original.characteristics.colors.bits() | ColorBitmask::BLUE.bits()
        );
        w.end_of_turn_cleanup().unwrap();
        let now = w.object(id).unwrap();
        assert_eq!(now.power, original.power);
        assert_eq!(now.characteristics.colors, original.characteristics.colors);
        assert_eq!(
            now.characteristics.subtypes,
            original.characteristics.subtypes
        );
        assert_eq!(
            now.characteristics.abilities,
            original.characteristics.abilities
        );
    });
}

/// REQ-EVENT-001. CR 615.10 distinguishes a printed prevention
/// allowance from the pool created by a resolving effect.
#[test]
fn req_event_001_prevention_independent_damage_events() {
    let (mut w, source) = world(0, 0);
    face_mut(&mut w, source).card_types = vec!["Land".into()];
    face_mut(&mut w, source).abilities.push(serde_json::from_value(json!({
        "kind":"REPLACEMENT","abilityId":"test.shield",
        "match":{"event":"DAMAGE_DEALT","filters":{"combat":true,"source":{"pred":"IS_LAND"}},"affected":{"ref":"CONTROLLER"}},
        "replaceWith":[{"op":"PREVENT","amount":{"LITERAL":1}}]
    })).unwrap());
    let hit = |target, combat| GameEvent::Damage {
        source: Some(source),
        source_controller: Some(P1),
        target: crate::events::DamageTarget::Player(target),
        amount: 3,
        combat,
    };
    with_choices(w, |w, c| {
        w.emit(
            c,
            EventBatch::from_events(vec![
                hit(P1, true),
                hit(P1, true),
                hit(P1, false),
                hit(P2, true),
            ]),
        )
        .unwrap();
        assert_eq!(w.game.player(P1).unwrap().life(), 13);
        assert_eq!(w.game.player(P2).unwrap().life(), 17);
        w.emit(c, EventBatch::from_events(vec![hit(P1, true)]))
            .unwrap();
        assert_eq!(w.game.player(P1).unwrap().life(), 11);
        assert!(w.replacements.is_empty());
    });
}

/// REQ-CORE-004, REQ-DSL-010. The controller of the action privately
/// arranges a target opponent's library. No other cards are offered.
#[test]
fn req_dsl_010_library_other_player_private_order() {
    use crate::choice::{ChoiceSession, ChoiceType, Status};
    let (mut w, source) = world(5, 0);
    own_turn(&mut w);
    let cards = w.library(P2);
    let top = json!({"zones":["LIBRARY"],"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"},
        "ordering":{"by":"ZONE_POSITION","direction":"ASC"},"count":{"LITERAL":3}});
    let look: Instruction =
        serde_json::from_value(json!({"op":"LOOK_AT","objects":top,"player":{"ref":"CONTROLLER"}}))
            .unwrap();
    let order: Instruction = serde_json::from_value(
        json!({"op":"MOVE","objects":top,"toZone":"LIBRARY","position":"TOP",
        "choice":{"kind":"ORDER","chooser":{"ref":"CONTROLLER"},"hidden":true}}),
    )
    .unwrap();
    let ctx = environment::context(P1, source);
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.instruction(c, &ctx, &look)?;
        w.instruction(c, &ctx, &order)
    };
    let mut session = ChoiceSession::start(w.clone(), run).unwrap();
    let req = session.pending().expect("controller gets the order");
    assert_eq!(req.chooser, P1);
    assert_eq!(req.choice_type, ChoiceType::OrderCards);
    assert!(req.hidden);
    let wanted = vec![cards[1], cards[2], cards[0]];
    session
        .submit(
            req.request_id,
            ChoiceResponse::SubmitOrdering {
                top: wanted.clone(),
                bottom: vec![],
                graveyard: vec![],
            },
        )
        .unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("a second order was requested")
    };
    assert_eq!(state.library(P2)[..3], wanted);
    assert_eq!(state.library(P2)[3..], cards[3..]);
    let known = state.knowledge().position_known(&state.zones, P1, P2);
    assert_eq!(known.values().copied().collect::<Vec<_>>(), wanted);
    assert!(
        state
            .knowledge()
            .position_known(&state.zones, P2, P2)
            .is_empty()
    );
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert!(
        matches!(replay.status(),Status::Done{state:restored,..} if restored.library(P2)==state.library(P2))
    );
}

/// REQ-LAYER-001, REQ-LAYER-003. CR 608.2h, 701.10b-c. Negative
/// power is doubled with a negative modifier, sampling afresh each time.
#[test]
fn req_layer_001_double_stats_uses_current_signed_values() {
    let (mut w, id) = world(2, 0);
    let f = face_mut(&mut w, id);
    f.card_types = vec!["Creature".into()];
    f.power = Some(ValueExpressionAST::Literal(-2));
    f.toughness = Some(ValueExpressionAST::Literal(3));
    with_choices(w, |w, c| {
        let ctx = environment::context(P1, id);
        for (op, p, t) in [
            ("DOUBLE_POWER", -4, 3),
            ("DOUBLE_PT", -8, 6),
            ("DOUBLE_TOUGHNESS", -8, 12),
        ] {
            let group = json!([{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                 "modification":{"op":op}}]);
            let checked: Vec<fineprint_dsl::ability::StaticEffect> =
                serde_json::from_value(group.clone()).unwrap();
            crate::layers::statics::check_resolved(&checked).unwrap();
            let ins: Instruction = serde_json::from_value(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"UNTIL_END_OF_TURN"},"effects":group}))
            .unwrap();
            w.instruction(c, &ctx, &ins).unwrap();
            let live = w.object(id).unwrap();
            assert_eq!((live.power, live.toughness), (Some(p), Some(t)));
        }
        w.end_of_turn_cleanup().unwrap();
        let live = w.object(id).unwrap();
        assert_eq!((live.power, live.toughness), (Some(-2), Some(3)));
        for (layer, op) in [
            ("7b", json!({"op":"DOUBLE_POWER"})),
            ("7c", json!({"op":"DOUBLE_PT","extra":1})),
        ] {
            let bad: Vec<fineprint_dsl::ability::StaticEffect> = serde_json::from_value(json!([{
                "type":"CHAR","layer":layer,"affected":{"ref":"SELF"},"modification":op
            }]))
            .unwrap();
            assert!(crate::layers::statics::check_resolved(&bad).is_err());
        }
    });
}

/// REQ-API-002, REQ-DSL-010. CR 118.12. Payment is mandatory, not the
/// identity of the card. No affordable-cost or decline request is offered.
#[test]
fn req_api_002_paid_object_resolution_scope() {
    use crate::choice::{ChoiceSession, Status};
    let (mut w, source) = world(2, 0);
    let face = face_mut(&mut w, source);
    face.card_types = vec!["Creature".into()];
    face.power = Some(ValueExpressionAST::Literal(4));
    face.toughness = Some(ValueExpressionAST::Literal(3));
    own_turn(&mut w);
    let key = "cost.object.sacrificed.power";
    let effect: Instruction = serde_json::from_value(json!({
        "op":"UNLESS","payer":{"ref":"CONTROLLER"},"mandatory":true,
        "cost":[{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}],
        "body":[],
        "ifPaid":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MEMORY":key}}]
    }))
    .unwrap();
    let mut ctx = environment::context(P1, source);
    ctx.chosen
        .insert(key.into(), crate::interp::ChosenValue::Number(17));
    let run = |world: &mut World, c: &mut ChoiceContext<'_>| world.instruction(c, &ctx, &effect);
    let session = ChoiceSession::start(w.clone(), run).unwrap();
    let Status::Done { state, .. } = session.status() else {
        panic!("unexpected payment request")
    };
    assert!(state.zones.object(source).is_none());
    assert_eq!(state.player_stat(P1, &PlayerStat::Life), Some(24));
    assert!(state.play.hooks.paid_attributes.is_none());
    assert_eq!(ctx.chosen[key], crate::interp::ChosenValue::Number(17));
    let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
    assert_eq!(replay.state_hash(), session.state_hash());
}

/// REQ-API-002. A local X applies to both outcomes. CR 107.3,
/// 118.12. Declining after a mana ability keeps its mana and land tap.
#[test]
fn req_api_002_local_payment_x() {
    use crate::choice::{ChoiceSession, Status};
    let gain: Instruction = serde_json::from_value(json!({
        "op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":"X"
    }))
    .unwrap();
    for (life, pool, activate, pay) in [
        (false, 2, false, true),
        (false, 1, true, true),
        (false, 0, true, false),
        (false, 2, false, false),
        (true, 0, false, true),
    ] {
        let price = if life {
            json!({"cost":"PAY_LIFE","amount":"X"})
        } else {
            json!({"cost":"PAY_MANA","mana":"{X}"})
        };
        let effect: Instruction = serde_json::from_value(json!({
            "op":"UNLESS","payer":{"ref":"CONTROLLER"},"costX":{"LITERAL":2},
            "cost":[price],
            "body":[{"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":"X"}],
            "ifPaid":[gain]
        }))
        .unwrap();
        let (mut w, source) = world(2, 1);
        let face = face_mut(&mut w, source);
        face.card_types = vec!["Land".into()];
        face.subtypes = vec!["Island".into()];
        own_turn(&mut w);
        w.permanents.set_tapped(source, false).unwrap();
        for _ in 0..pool {
            w.mana_pool_mut(P1)
                .add(crate::mana::ManaUnit::new(ManaType::Blue, source));
        }
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
            let mut ctx = environment::context(P1, source);
            ctx.x = Some(9);
            world.instruction(c, &ctx, &effect)?;
            world.instruction(c, &ctx, &gain)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        if activate {
            let id = session.pending().unwrap().request_id;
            session
                .submit(
                    id,
                    ChoiceResponse::PayCosts {
                        auto_pay: false,
                        methods: vec![],
                        mana_abilities: vec![(source, "intrinsic:Island".into())],
                    },
                )
                .unwrap();
        }
        let id = session.pending().unwrap().request_id;
        let yes = ChoiceResponse::PayCosts {
            auto_pay: true,
            methods: vec![],
            mana_abilities: vec![],
        };
        if activate && !pay {
            let before = session.state_hash();
            assert!(session.submit(id, yes.clone()).is_err());
            assert_eq!(before, session.state_hash());
        }
        session
            .submit(
                id,
                if pay {
                    yes
                } else {
                    ChoiceResponse::DeclineOptionalPayment
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected payment prompt")
        };
        assert_eq!(
            state.mana_pool(P1).len(),
            if pay { 0 } else { pool + usize::from(activate) }
        );
        assert_eq!(
            state.permanents.get(source).unwrap().status().tapped,
            activate
        );
        assert_eq!(
            state.player_stat(P1, &PlayerStat::Life),
            Some(if life {
                29
            } else if pay {
                31
            } else {
                27
            })
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }
}

/// REQ-API-002. CR 118.3c, 118.12, 605.3a. No activation is forced
/// even when mana from an untapped land would cover the entire price.
#[test]
fn req_api_002_required_resolution_payment_from_mana() {
    use crate::choice::{ChoicePayload, ChoiceSession, Status};
    let effect: Instruction = serde_json::from_value(json!({
        "op":"UNLESS","payer":{"ref":"CONTROLLER"},"mandatory":true,
        "cost":[{"cost":"PAY_MANA","mana":"{U}"}],
        "body":[{"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}],
        "ifPaid":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]
    }))
    .unwrap();
    for (pool, activate) in [(true, false), (false, true), (false, false)] {
        let (mut w, source) = world(2, 1);
        let face = face_mut(&mut w, source);
        face.card_types = vec!["Land".into()];
        face.subtypes = vec!["Island".into()];
        own_turn(&mut w);
        w.permanents.set_tapped(source, false).unwrap();
        if pool {
            w.mana_pool_mut(P1)
                .add(crate::mana::ManaUnit::new(ManaType::Blue, source));
        }
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
            world.instruction(c, &environment::context(P1, source), &effect)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        if activate {
            let id = session.pending().unwrap().request_id;
            session
                .submit(
                    id,
                    ChoiceResponse::PayCosts {
                        auto_pay: false,
                        methods: vec![],
                        mana_abilities: vec![(source, "intrinsic:Island".into())],
                    },
                )
                .unwrap();
        }
        let req = session.pending().unwrap().clone();
        let ChoicePayload::PayManaAndCosts {
            optional,
            cancellable,
            ..
        } = req.payload
        else {
            panic!("expected mana window");
        };
        assert!(!cancellable);
        if pool || activate {
            assert!(!optional);
            let before = session.state_hash();
            assert!(
                session
                    .submit(req.request_id, ChoiceResponse::DeclineOptionalPayment)
                    .is_err()
            );
            assert_eq!(session.state_hash(), before);
            session
                .submit(
                    req.request_id,
                    ChoiceResponse::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    },
                )
                .unwrap();
        } else {
            assert!(optional);
            session
                .submit(req.request_id, ChoiceResponse::DeclineOptionalPayment)
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected payment prompt")
        };
        assert_eq!(state.mana_pool(P1).len(), 0);
        assert_eq!(
            state.permanents.get(source).unwrap().status().tapped,
            activate
        );
        assert_eq!(
            state.player_stat(P1, &PlayerStat::Life),
            Some(if pool || activate { 22 } else { 17 })
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }
}

/// REQ-API-002. CR 118.12. A nonmana cost may still need a choice of card.
#[test]
fn req_api_002_required_resolution_payment() {
    use crate::choice::{ChoicePayload, ChoiceSession, Status};
    let effect: Instruction = serde_json::from_value(json!({
        "op":"UNLESS","payer":{"ref":"CONTROLLER"},"mandatory":true,
        "cost":[{"cost":"DISCARD","selector":{"zones":["HAND"],"pred":"OWNED_BY",
            "player":{"ref":"CONTROLLER"}},"count":{"LITERAL":1}}],
        "body":[{"op":"LOSE_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}],
        "ifPaid":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]
    }))
    .unwrap();
    for hand in 0..=2 {
        let (w, source) = world(3, hand);
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
            world.instruction(c, &environment::context(P1, source), &effect)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        if hand == 2 {
            let request = session.pending().unwrap().clone();
            let ChoicePayload::SelectObjectsFromZone { candidates } = &request.payload else {
                panic!("expected a card, never a payment prompt")
            };
            assert_eq!(candidates.len(), 2);
            let before = session.state_hash();
            assert!(
                session
                    .submit(request.request_id, ChoiceResponse::DeclineOptionalPayment)
                    .is_err()
            );
            assert_eq!(session.state_hash(), before);
            session
                .submit(
                    request.request_id,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: vec![candidates[1]],
                    },
                )
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected payment prompt")
        };
        assert_eq!(
            state.player_stat(P1, &PlayerStat::Life),
            Some(if hand == 0 { 19 } else { 22 })
        );
        assert_eq!(
            state.player_stat(P1, &PlayerStat::HandSize),
            Some(i64::from(hand.saturating_sub(1)))
        );
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(replay.state_hash(), session.state_hash());
    }
}

/// REQ-DSL-010, REQ-CAST-001. CR 305.1, 400.7j, 701.18b.
/// A grant can apply to spells, lands, or both. An opponent's turn
/// doesn't open a grant that starts during the controller's next turn.
#[test]
fn req_dsl_010_library_permission_begins_during_next_turn() {
    let (mut w, source) = world(5, 0);
    own_turn(&mut w);
    let mut moved = Vec::new();
    for (i, id) in w.library(P1).into_iter().take(2).enumerate() {
        let face = face_mut(&mut w, id);
        face.card_types = vec![if i == 0 {
            "Land".into()
        } else {
            "Sorcery".into()
        }];
        // Exercise permission timing independently of mana availability.
        face.mana_cost = (i != 0).then(|| fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
        face.subtypes.clear();
        face.power = None;
        face.toughness = None;
        moved.push(
            w.move_card(id, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap(),
        );
    }
    let grant = |w: &mut World, restriction: &str| {
        run_for_all(
            w,
            source,
            json!({"op":"PLAY_PERMISSION_GRANT",
          "objects":{"zones":["EXILE"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
          "who":{"ref":"CONTROLLER"},"alsoAs":restriction,
          "duration":{"kind":"UNTIL_END_OF_YOUR_NEXT_TURN"}}),
        )
    };
    let check = |w: &World, land: bool, cast: bool| {
        assert_eq!(
            w.land_candidates(P1).iter().any(|x| x.object == moved[0]),
            land
        );
        assert_eq!(
            w.cast_candidates(P1).iter().any(|x| x.object == moved[1]),
            cast
        );
        assert!(!w.land_candidates(P2).iter().any(|x| x.object == moved[0]));
        assert!(!w.cast_candidates(P2).iter().any(|x| x.object == moved[1]));
    };
    grant(&mut w, "CAST_DURING_NEXT_TURN");
    check(&w, false, false);
    w.end_of_turn_cleanup().unwrap();
    w.game.set_turn_number(2);
    w.game.set_active_player(Some(P2)).unwrap();
    w.begin_turn(P2).unwrap();
    check(&w, false, false);
    w.end_of_turn_cleanup().unwrap();
    w.game.set_turn_number(3);
    w.game.set_active_player(Some(P1)).unwrap();
    w.begin_turn(P1).unwrap();
    check(&w, false, true);
    w.end_of_turn_cleanup().unwrap();
    check(&w, false, false);
    grant(&mut w, "CAST_ONLY");
    check(&w, false, true);
    grant(&mut w, "PLAY_DURING_NEXT_TURN");
    check(&w, false, true);
    w.game.set_turn_number(4);
    w.begin_turn(P1).unwrap();
    check(&w, true, true);
    w.end_of_turn_cleanup().unwrap();
    check(&w, false, false);
}

/// REQ-DSL-010, REQ-CORE-004. CR 701.20a-b. The first matching card
/// is included, its successor stays private, and the library is not reordered.
#[test]
fn req_dsl_010_library_until_prefix_and_exhaustion() {
    for (count, expected) in [(0, 0), (1, 2), (2, 4), (3, 5)] {
        let (mut w, source) = world(5, 0);
        let ids = w.library(P1);
        for (n, id) in ids.iter().enumerate() {
            let ty = if n == 1 || n == 3 { "Land" } else { "Creature" };
            face_mut(&mut w, *id).card_types = vec![ty.into()];
        }
        let mut ctx = environment::context(P1, source);
        ctx.bindings
            .insert("$libraryMatched".into(), vec![Referent::Object(source)]);
        let outer = ctx.bindings.clone();
        let op:Instruction=serde_json::from_value(json!({
            "op":"LIBRARY_UNTIL","player":{"ref":"CONTROLLER"},"filter":{"pred":"IS_LAND"},"count":{"LITERAL":count},
            "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        })).unwrap();
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op)
            .unwrap();
        assert_eq!(ctx.bindings, outer);
        assert_eq!(w.library(P1), ids);
        for (n, id) in ids.iter().enumerate() {
            assert_eq!(
                w.knowledge().known_to(&w.zones, *id).unwrap().contains(&P2),
                n < expected
            );
        }
        assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(21));
        assert!(super::host_tests::faults(&w).is_empty());
    }
}

/// REQ-DSL-010, REQ-API-002. CR 400.7j, 701.13a. Match in exile,
/// move only the match to hand, leave the preceding card in exile
/// and never include a card already outside the library.
#[test]
fn req_dsl_010_library_until_exile_uses_new_incarnations() {
    let (mut w, source) = world(5, 0);
    let other = w.library(P2)[0];
    let old = w
        .move_card(other, ZoneKind::Exile, None, ZoneChangeCause::Other)
        .unwrap();
    let before = w.library(P1);
    let cards: Vec<_> = before
        .iter()
        .map(|id| w.zones.object(*id).unwrap().card)
        .collect();
    for (n, id) in before.iter().enumerate() {
        face_mut(&mut w, *id).card_types = vec![if n == 1 {
            "Land".into()
        } else {
            "Creature".into()
        }];
    }
    run_for_all(
        &mut w,
        source,
        json!({
            "op":"LIBRARY_UNTIL","player":{"ref":"CONTROLLER"},"filter":{"pred":"IS_LAND"},"exile":true,
            "body":[{"op":"MOVE","objects":{"ref":"BOUND","var":"$libraryMatched"},"toZone":"HAND"},
                    {"op":"PLAY_PERMISSION_GRANT","objects":{"ref":"BOUND","var":"$libraryOther"},
                     "who":{"ref":"CONTROLLER"},"duration":{"kind":"UNTIL_END_OF_TURN"}}]
        }),
    );
    assert_eq!(w.library(P1), before[2..]);
    let exiled = w.zones.object_of_card(cards[0]).unwrap();
    assert_ne!(exiled, before[0]);
    assert_eq!(w.zones.object(exiled).unwrap().zone, ZoneId::Exile);
    assert_eq!(w.zones.object(old).unwrap().zone, ZoneId::Exile);
    assert_eq!(
        w.zones.contents(ZoneId::Hand(P1)),
        vec![w.zones.object_of_card(cards[1]).unwrap()]
    );
    assert_eq!(w.play.hooks.grants.len(), 1);
    assert_eq!(w.play.hooks.grants[0].0.object, exiled);
    assert!(super::host_tests::faults(&w).is_empty());
}

/// REQ-CAST-001, REQ-CAST-002. CR 601.2b–c, 707.2. Announcement,
/// affordability probes and retargeting a copy all use the same X.
#[test]
fn req_cast_001_target_count_tracks_x() {
    use crate::casting::{CastKind, CastRequest, CastState, CostChoice, Proposal};
    use fineprint_dsl::mana::ManaCostDSL;
    for exact in [false, true] {
        let (mut w, _) = world(2, 1);
        own_turn(&mut w);
        let object = GameStartHost::hand(&w, P1)[0];
        let f = face_mut(&mut w, object);
        f.card_types = vec!["Sorcery".into()];
        f.mana_cost = Some(ManaCostDSL::parse("{X}").unwrap());
        f.abilities = serde_json::from_value(json!([{
            "kind":"SPELL","abilityId":"targets",
            "targets":[{"slot":0,"selector":{"zones":["BATTLEFIELD"]},"min":0,"max":4294967295u32,
                "xBound":if exact {"EXACT"}else{"UP_TO"}}],
            "effect":[{"op":"TAP_OR_UNTAP","action":"UNTAP","objects":{"ref":"TARGET","slot":0}}]
        }]))
        .unwrap();
        let req = CastRequest {
            caster: P1,
            object,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        for x in 0..=2 {
            let costs = CostChoice {
                x: Some(x),
                ..Default::default()
            };
            let specs = CastState::target_slots(&w, &req, &[], &costs);
            assert_eq!((specs[0].min, specs[0].max), (if exact { x } else { 0 }, x));
            assert_eq!(specs[0].candidates.len(), 1);
            assert_eq!(
                matches!(
                    w.announce_at(&req, Some(x)),
                    super::resolve::Announce::Legal(_)
                ),
                !exact || x <= 1
            );
        }
        let costs = CostChoice {
            x: Some(1),
            ..Default::default()
        };
        let slots = CastState::target_slots(&w, &req, &[], &costs);
        let id = w.put_on_stack(&req);
        w.finish_entry(
            &req,
            id,
            &Proposal {
                costs,
                targets: vec![slots[0].candidates.clone()],
                ..Proposal::default()
            },
        )
        .unwrap();
        let copy = crate::casting::CopyState::target_slots(&w, id, P2);
        assert_eq!((copy[0].min, copy[0].max), (u64::from(exact), 1));
    }
}

/// REQ-CAST-001, REQ-DSL-005. CR 107.3i, 601.2c. A number of targets that the text defines is
/// counted as the targets are chosen, needs no announced X, and never goes below zero.
#[test]
fn req_dsl_005_target_count_follows_a_defined_value() {
    use crate::casting::{CastKind, CastRequest, CastState, CostChoice};
    let (mut w, _) = world(2, 1);
    own_turn(&mut w);
    let object = GameStartHost::hand(&w, P1)[0];
    let hand = i64::try_from(GameStartHost::hand(&w, P1).len()).unwrap();
    let count = json!({"COUNT":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}});
    for (less, expected) in [(0, hand), (hand - 1, 1), (hand + 4, 0)] {
        let value = json!({"MATH":{"op":"SUB","lhs":count,"rhs":{"LITERAL":less}}});
        let f = face_mut(&mut w, object);
        f.card_types = vec!["Sorcery".into()];
        f.abilities = serde_json::from_value(json!([{
            "kind":"SPELL","abilityId":"targets",
            "targets":[{"slot":0,"selector":{"zones":["BATTLEFIELD"]},"min":0,"max":4294967295u32,
                "xBound":{"upTo":value}}],
            "effect":[{"op":"TAP_OR_UNTAP","action":"UNTAP","objects":{"ref":"TARGET","slot":0}}]
        }]))
        .unwrap();
        let req = CastRequest {
            caster: P1,
            object,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let specs = CastState::target_slots(&w, &req, &[], &CostChoice::default());
        assert_eq!(
            (specs[0].min, specs[0].max),
            (0, u64::try_from(expected).unwrap())
        );
        assert!(matches!(
            w.announce_at(&req, None),
            super::resolve::Announce::Legal(_)
        ));
    }
}

/// REQ-CAST-001, REQ-DSL-010. A free price applies only to the
/// permission that granted it, including its player and time window.
#[test]
fn req_cast_001_free_permission_has_its_own_window() {
    let (mut w, source) = world(5, 0);
    own_turn(&mut w);
    let id = w.library(P1)[0];
    let face = face_mut(&mut w, id);
    face.card_types = vec!["Sorcery".into()];
    face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{8}").unwrap());
    face.subtypes.clear();
    face.power = None;
    face.toughness = None;
    let object = w
        .move_card(id, ZoneKind::Exile, None, ZoneChangeCause::Other)
        .unwrap();
    let grant = |w: &mut World, mode: &str| {
        run_for_all(
            w,
            source,
            json!({"op":"PLAY_PERMISSION_GRANT",
            "objects":{"zones":["EXILE"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
            "who":{"ref":"CONTROLLER"},"alsoAs":mode,
            "duration":{"kind":"UNTIL_END_OF_YOUR_NEXT_TURN"}}),
        )
    };
    let modes = |w: &World, p| {
        w.cast_candidates(p)
            .into_iter()
            .filter(|c| c.object == object)
            .map(|c| c.cast_mode)
            .collect::<Vec<_>>()
    };
    grant(&mut w, "CAST_ONLY");
    grant(&mut w, "CAST_FREE_DURING_NEXT_TURN");
    assert!(modes(&w, P1).is_empty());
    w.end_of_turn_cleanup().unwrap();
    w.game.set_turn_number(2);
    w.game.set_active_player(Some(P2)).unwrap();
    w.begin_turn(P2).unwrap();
    assert!(modes(&w, P1).is_empty());
    assert!(modes(&w, P2).is_empty());
    w.end_of_turn_cleanup().unwrap();
    w.game.set_turn_number(3);
    w.game.set_active_player(Some(P1)).unwrap();
    w.begin_turn(P1).unwrap();
    assert_eq!(modes(&w, P1), ["WITHOUT_PAYING"]);
    assert!(modes(&w, P2).is_empty());
    w.end_of_turn_cleanup().unwrap();
    assert!(modes(&w, P1).is_empty());
}

/// REQ-CAST-001, REQ-DSL-005. CR 700.2d. One legal mode can be
/// chosen three times and each occurrence has its own target.
#[test]
fn req_cast_001_repeated_mode_targets_are_independent() {
    use crate::casting::{CastKind, CastRequest, CastState, CostChoice, Proposal};
    use crate::choice::ChoiceTarget;
    let (mut w, _) = world(2, 1);
    own_turn(&mut w);
    let object = GameStartHost::hand(&w, P1)[0];
    let face = face_mut(&mut w, object);
    face.card_types = vec!["Instant".into()];
    face.abilities = serde_json::from_value(json!([{
        "kind":"SPELL","abilityId":"repeat","effect":[],
        "modes":{"min":3,"max":3,"repeatsAllowed":true,"modes":[
            {"id":"restore","targets":[{"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}],
             "effect":[{"op":"GAIN_LIFE","player":{"ref":"TARGET","slot":0},"amount":{"LITERAL":2}}]},
            {"id":"remove","targets":[{"slot":1,"min":1,"max":1,"selector":{"zones":["GRAVEYARD"]}}],
             "effect":[{"op":"MOVE","objects":{"ref":"TARGET","slot":1},"toZone":"EXILE"}]}
        ]}
    }])).expect("repeated modes");
    let req = CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    };
    let spec = w.mode_spec(&req).expect("modes");
    assert!(spec.repeats_allowed);
    assert_eq!((spec.min, spec.max), (3, 3));
    let chosen = vec![0, 0, 0];
    let slots = w.target_slots(&req, &chosen, &CostChoice::default());
    assert_eq!(slots.len(), 3);
    for slot in slots {
        assert!(slot.candidates.contains(&ChoiceTarget::Player(P1)));
        assert!(slot.candidates.contains(&ChoiceTarget::Player(P2)));
    }
    let proposed = Proposal {
        modes: chosen,
        targets: [P1, P2, P2].map(|p| vec![ChoiceTarget::Player(p)]).to_vec(),
        ..Proposal::default()
    };
    let id = w.put_on_stack(&req);
    w.finish_entry(&req, id, &proposed).expect("announced");
    with_choices(w, |w, c| {
        w.resolve_top(c).expect("resolve");
        assert!(w.stack_is_empty());
        assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(22));
        assert_eq!(w.player_stat(P2, &PlayerStat::Life), Some(24));
    });
}

/// REQ-CAST-001. CR 118.14, 609.4b. Check both action previews
/// and the irreversible payment, including the actual color spent.
#[test]
fn req_cast_001_spending_as_scope_matches_preview_and_history() {
    for nested in [false, true] {
        let (mut w, source) = world(2, 0);
        own_turn(&mut w);
        let id = w.library(P1)[0];
        let face = face_mut(&mut w, id);
        face.card_types = vec!["Instant".into()];
        face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{C}").unwrap());
        face.abilities.clear();
        face.subtypes.clear();
        face.power = None;
        face.toughness = None;
        let object = w
            .move_card(id, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        w.mana_pool_mut(P1)
            .add(crate::mana::ManaUnit::new(ManaType::Red, source));
        let ctx = super::environment::context(P1, object);
        let cast = |mode| {
            serde_json::from_value::<Instruction>(json!({
                "op":"CAST_FROM","objects":{"ref":"SELF"},"spendAs":mode
            }))
            .unwrap()
        };
        let grant = |w: &mut World, mode: &str| {
            run_for_all(
                w,
                source,
                json!({
                    "op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
                    "who":{"ref":"CONTROLLER"},"alsoAs":mode,"duration":{"kind":"UNTIL_END_OF_TURN"}
                }),
            )
        };
        let action = ChoiceResponse::InitiateCast {
            object,
            face_index: 0,
            cast_mode: "NORMAL".into(),
        };
        grant(&mut w, "CAST_ONLY:ANY_COLOR");
        assert!(!w.priority_actions(P1).contains(&action));
        assert!(!w.nested_cast_offered(&ctx, &cast("ANY_COLOR")).unwrap());
        assert!(w.nested_cast_offered(&ctx, &cast("ANY_TYPE")).unwrap());
        let c = &mut ChoiceContext::auto_default();
        if nested {
            w.stack_instruction(c, &ctx, &cast("ANY_TYPE")).unwrap();
        } else {
            grant(&mut w, "CAST_ONLY:ANY_TYPE");
            assert!(w.priority_actions(P1).contains(&action));
            assert!(!w.nested_cast_offered(&ctx, &cast("ANY_COLOR")).unwrap());
            w.take_action(P1, &action, c).unwrap();
        }
        assert!(w.play.spending.is_none());
        assert!(w.mana_pool(P1).is_empty());
        let spell = w.play.stack.last().unwrap().id;
        let history = w.memories.get(spell).unwrap().spell_history().unwrap();
        assert_eq!(
            history.mana_spent.get(&("red".into(), "nonsnow".into())),
            Some(&1)
        );
    }
}

/// REQ-CAST-002. CR 601.3, 614.1a. Where two permissions compete,
/// the player chooses the route. Neither route follows a different spell.
#[test]
fn req_cast_002_timed_grave_placement_is_part_of_route() {
    use crate::choice::{ChoiceSession, Status};
    let (mut w, source) = world(2, 0);
    own_turn(&mut w);
    let id = w.library(P1)[0];
    let f = face_mut(&mut w, id);
    f.card_types = vec!["Instant".into()];
    f.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
    f.abilities.clear();
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    let object = w
        .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    let grant = |w: &mut World, exile| {
        run_for_all(
            w,
            source,
            json!({
                "op":"PLAY_PERMISSION_GRANT","objects":{"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
                "who":{"ref":"CONTROLLER"},"alsoAs":"CAST_ONLY","exileOnGraveyard":exile,
                "duration":{"kind":"UNTIL_END_OF_TURN"}
            }),
        )
    };
    let response = ChoiceResponse::InitiateCast {
        object,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.take_action(P1, &response, c);
    grant(&mut w, true);
    let mut only = w.clone();
    run(&mut only, &mut ChoiceContext::auto_default()).unwrap();
    assert_eq!(only.play.stack_grave_exile.len(), 1);
    grant(&mut w, false);
    for choice in [0, 1] {
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().unwrap();
        assert_eq!(request.chooser, P1);
        let id = request.request_id;
        session
            .submit(
                id,
                ChoiceResponse::SelectModes {
                    modes: vec![choice],
                },
            )
            .unwrap();
        let replay = ChoiceSession::replay(w.clone(), run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
        let Status::Done { state, .. } = session.status() else {
            panic!("missing cast")
        };
        let mut state = state.clone();
        state.expire_grants_and_shields(|_| true);
        assert!(state.play.hooks.grants.is_empty());
        state
            .resolve_top(&mut ChoiceContext::auto_default())
            .unwrap();
        let zone = if choice == 1 {
            ZoneId::Exile
        } else {
            ZoneId::Graveyard(P1)
        };
        assert_eq!(state.zones.contents(zone).len(), 1);
        assert!(state.play.stack_grave_exile.is_empty());
    }
}

/// REQ-EVENT-001, REQ-API-002. CR 701.19c and 704.5g-h. A ban
/// stops an existing or newly created shield from applying, whether
/// destruction comes from a spell or a state-based action.
#[test]
fn req_event_001_regeneration_bans_check_the_destruction_batch() {
    for (printed, lethal, expire) in [
        (true, false, false),
        (true, true, false),
        (false, true, false),
        (false, false, false),
        (false, false, true),
        (false, true, true),
    ] {
        let (mut w, id) = world(3, 0);
        let mut choices = ChoiceContext::auto_default();
        let ctx = environment::context(P1, id);
        let rule = json!({"type":"RULE","kind":"PROHIBITION","action":"REGENERATE","objects":{"ref":"SELF"}});
        if printed {
            face_mut(&mut w, id).abilities.push(
                serde_json::from_value(json!({
                    "kind":"STATIC","abilityId":"ban","effects":[rule]
                }))
                .unwrap(),
            );
            w.rebuild_statics().unwrap();
        } else {
            let instruction = serde_json::from_value(json!({
                "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                "effects":[rule]
            }))
            .unwrap();
            w.instruction(&mut choices, &ctx, &instruction).unwrap();
        }
        if expire {
            w.end_of_turn_cleanup().unwrap();
        }
        w.permanents.set_tapped(id, false).unwrap();
        let objects = ObjectSelectorAST::Ref(ReferenceAST::SelfRef);
        w.instruction(
            &mut choices,
            &ctx,
            &Instruction::Regenerate {
                objects: objects.clone(),
                then: None,
            },
        )
        .unwrap();
        assert!(!w.replacements.is_empty());
        if lethal {
            w.events.markers_mut().set_damage(id, 2);
            w.sba_pass(&mut choices).unwrap();
        } else {
            w.instruction(
                &mut choices,
                &ctx,
                &Instruction::Destroy {
                    objects,
                    no_regeneration: None,
                },
            )
            .unwrap();
        }
        assert!(w.replacements.blocked_regeneration.is_empty());
        assert_eq!(
            w.permanents.get(id).is_some(),
            expire,
            "printed={printed}, lethal={lethal}, expiration={expire}"
        );
        if expire {
            assert!(w.object(id).unwrap().tapped);
        }
    }
}

/// REQ-CAST-001. CR 118.12a. Re-evaluate the target's controller
/// before asking. Only that player sees their candidate hand cards.
#[test]
fn req_cast_001_unless_payment_uses_live_controller_and_private_hand() {
    use crate::choice::{ChoicePayload, ChoiceSession, Status};
    let (mut w, id) = world(2, 2);
    own_turn(&mut w);
    let mut ctx = environment::context(P2, id);
    ctx.targets.push(Some(Referent::Object(id)));
    let step:Instruction=serde_json::from_value(json!({
        "op":"UNLESS","payer":{"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}},
        "cost":[{"cost":"DISCARD","selector":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},"count":{"LITERAL":1}}],
        "body":[{"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":0},"action":"UNTAP"}]
    })).unwrap();
    let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &step);
    let hand = w.zones.contents(ZoneId::Hand(P1));
    for pay in [false, true] {
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let q = session.pending().unwrap();
        assert_eq!(q.chooser, P1);
        session
            .submit(
                q.request_id,
                if pay {
                    ChoiceResponse::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    }
                } else {
                    ChoiceResponse::DeclineOptionalPayment
                },
            )
            .unwrap();
        if pay {
            let select = session.pending().unwrap();
            assert_eq!(select.chooser, P1);
            assert!(select.hidden && select.reveal_to.is_empty());
            let ChoicePayload::SelectObjectsFromZone { candidates } = &select.payload else {
                panic!("missing hand selection")
            };
            assert_eq!(candidates.len(), 2);
            assert!(candidates.iter().all(|card| hand.contains(card)));
            session
                .submit(
                    select.request_id,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: vec![hand[1]],
                    },
                )
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("payment incomplete")
        };
        assert_eq!(state.permanents.get(id).unwrap().status().tapped, pay);
        assert_eq!(
            state.zones.contents(ZoneId::Hand(P1)).len(),
            if pay { 1 } else { 2 }
        );
        assert_eq!(
            session.state_hash(),
            ChoiceSession::replay(w.clone(), run, session.answers())
                .unwrap()
                .state_hash()
        );
    }
    // The target changed controllers between announcement and resolution.
    let transfer = Instruction::GainControl {
        objects: ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 }),
        player: None,
        duration: DurationAST::Permanent,
    };
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &transfer)
        .unwrap();
    // CR 118.3: with no card to discard, P2 isn't asked.
    let session = ChoiceSession::start(w.clone(), run).unwrap();
    assert!(session.pending().is_none());
    let card = w.zones.contents(ZoneId::Library(P2))[0];
    let cause = crate::events::ZoneChangeCause::Other;
    w.move_card(card, ZoneKind::Hand, None, cause).unwrap();
    let session = ChoiceSession::start(w, run).unwrap();
    assert_eq!(session.pending().unwrap().chooser, P2);
}

/// REQ-API-002, REQ-CAST-001. CR 118.12a, 701.6a. A tax measured
/// against the spell controller's hand can be zero. Declining it is
/// different from choosing to pay zero. The payment branch can do more.
#[test]
fn req_cast_001_counter_tax_uses_the_live_payers_hand() {
    use crate::casting::{CastKind, CastRequest, CastState};
    use crate::choice::{ChoiceSession, Status};
    let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
    let fee = json!([{"cost":"DISCARD","selector":hand,"count":{"COUNT":hand}}]);
    let target = json!({"ref":"TARGET","slot":0});
    for remaining in [0, 1] {
        let (mut w, source) = world(3, remaining + 1);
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
        let normal = json!({"op":"COUNTER_SPELL","objects":target,"unless":fee});
        let branch = json!({"op":"UNLESS","payer":{"ref":"CONTROLLER_OF","of":target},"cost":fee,
            "body":[{"op":"COUNTER_SPELL","objects":target}],
            "ifPaid":[{"op":"TAP_OR_UNTAP","objects":{"ref":"SELF"},"action":"UNTAP"}]});
        for (has_branch, raw) in [(false, normal), (true, branch)] {
            let step: Instruction = serde_json::from_value(raw).unwrap();
            for pay in [false, true] {
                let mut session =
                    ChoiceSession::start(w.clone(), |w, c| w.instruction(c, &ctx, &step)).unwrap();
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
                    panic!("the entire hand is one specified payment")
                };
                assert_eq!(state.stack_is_empty(), !pay);
                assert_eq!(
                    state.zones.contents(ZoneId::Hand(P1)).len(),
                    if pay { 0 } else { remaining as usize }
                );
                assert_eq!(
                    state.permanents.get(source).unwrap().status().tapped,
                    !(pay && has_branch)
                );
            }
        }
    }
}

/// REQ-DSL-003, REQ-EVENT-002. CR 101.4, 401.2, 608.2e.
/// A top-of-library cutoff belongs to each library independently.
/// One selection, one life batch and one simultaneous move.
#[test]
fn req_event_002_per_library_positions_and_recipient_values() {
    use fineprint_dsl::mana::ManaCostDSL;
    let (mut w, source) = world(3, 0);
    let initial = [P1, P2].map(|owner| w.library(owner));
    for (cards, cost) in initial.iter().zip(["{2}", "{5}"]) {
        face_mut(&mut w, cards[0]).mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    }
    let everyone = json!({"players":"ALL_PLAYERS"});
    let top = json!({"zones":["LIBRARY"],"op":"AND","conditions":[
        {"pred":"OWNED_BY","player":everyone},
        {"pred":"ZONE_POSITION","cmp":"LT","value":{"LITERAL":1}}]});
    let key = "library.3";
    run_for_all(
        &mut w,
        source,
        json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":top}),
    );
    let same = json!({"pred":"SAME_AS","ref":"REMEMBERED","key":key});
    let viewed = json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key});
    run_for_all(&mut w, source, json!({"op":"REVEAL","objects":viewed}));
    let mark = w.events.log().len();
    run_for_all(
        &mut w,
        source,
        json!({"op":"LOSE_LIFE","player":everyone,
        "amount":{"AGGREGATE":{"op":"SUM","attr":"MANA_VALUE","selector":{"zones":["LIBRARY"],"op":"AND","conditions":[same,
            {"pred":"OWNED_BY","player":{"ref":"BOUND","var":"$effectRecipient"}}]}}}}),
    );
    assert_eq!(w.events.log().batches()[mark].events.len(), 2);
    assert_eq!(w.player_stat(P1, &PlayerStat::Life), Some(18));
    assert_eq!(w.player_stat(P2, &PlayerStat::Life), Some(15));
    let mark = w.events.log().len();
    run_for_all(
        &mut w,
        source,
        json!({"op":"MOVE","objects":viewed,"toZone":"HAND"}),
    );
    assert_eq!(w.events.log().batches()[mark].events.len(), 2);
    for (owner, cards) in [P1, P2].into_iter().zip(initial) {
        assert_eq!(w.library(owner), cards[1..]);
        assert_eq!(w.zones.contents(ZoneId::Hand(owner)).len(), 1);
    }
}

/// REQ-CAST-002, REQ-DSL-010. CR 400.7j, 611.2b, 701.17c.
/// The permission tracks the mill result, and ends permanently upon
/// the first loss of control of the source.
#[test]
fn req_cast_002_mill_permission_expires_on_control_change() {
    let (mut w, source) = world(2, 0);
    own_turn(&mut w);
    let top = w.library(P1)[0];
    let card = w.zones.object(top).unwrap().card;
    face_mut(&mut w, top).card_types = vec!["Land".into()];
    run_for_all(
        &mut w,
        source,
        json!({"op":"FOLLOW_MOVE","bind":"$movedCards","body":[
            {"op":"MILL","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}},
            {"op":"PLAY_PERMISSION_GRANT","who":{"ref":"CONTROLLER"},
                "objects":{"zones":["GRAVEYARD","EXILE"],"pred":"SAME_AS","ref":"BOUND","var":"$movedCards"},
                "duration":{"kind":"WHILE_CONTROLLED_BY","player":{"ref":"CONTROLLER"}}}
        ]}),
    );
    let moved = w.zones.object_of_card(card).unwrap();
    assert_ne!(top, moved);
    assert!(w.land_candidates(P1).iter().any(|l| l.object == moved));
    assert!(!w.land_candidates(P2).iter().any(|l| l.object == moved));
    for p in [P2, P1] {
        w.permanents
            .set_controller(source, p, w.turn_number())
            .unwrap();
        w.expire_flow(None).unwrap();
        assert!(w.play.hooks.grants.is_empty());
        assert!(!w.land_candidates(P1).iter().any(|l| l.object == moved));
    }
}

/// REQ-CORE-004, REQ-CAST-002. CR 406.3. Only the instructed
/// player can identify the hidden cards. The enumeration of legal
/// plays must not reveal a face after a face-down pile is shuffled.
#[test]
fn req_cast_002_hidden_exile_permissions_respect_look_visibility() {
    let (mut w, source) = world(3, 0);
    own_turn(&mut w);
    let initial = w.library(P2);
    for &id in &initial {
        face_mut(&mut w, id).card_types = vec!["Land".into()];
    }
    let key = "action.impulse.exiled.4";
    run_for_all(
        &mut w,
        source,
        json!({"op":"REMEMBER","key":key,"into":"MEMORY",
        "objects":{"zones":["LIBRARY"],"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"},
            "ordering":{"by":"ZONE_POSITION","direction":"ASC"},"count":{"LITERAL":2}}}),
    );
    run_for_all(
        &mut w,
        source,
        json!({"op":"MOVE","objects":{"ref":"REMEMBERED","key":key},
        "toZone":"EXILE","faceDown":true}),
    );
    let exiled = w.zones.contents(ZoneId::Exile);
    assert_eq!(exiled.len(), 2);
    assert_eq!(w.library(P2), initial[2..]);
    let known = json!({"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key});
    run_for_all(
        &mut w,
        source,
        json!({"op":"LOOK_AT","objects":known,"player":{"ref":"CONTROLLER"}}),
    );
    run_for_all(
        &mut w,
        source,
        json!({"op":"PLAY_PERMISSION_GRANT","objects":known,
        "who":{"ref":"CONTROLLER"},"duration":{"kind":"PERMANENT"}}),
    );
    for &id in &exiled {
        assert!(w.zones.object(id).unwrap().face_down);
        assert_eq!(w.knowledge().can_identify(&w.zones, P1, id), Ok(true));
        assert_eq!(w.knowledge().can_identify(&w.zones, P2, id), Ok(false));
        assert!(w.land_candidates(P1).iter().any(|l| l.object == id));
        assert!(!w.land_candidates(P2).iter().any(|l| l.object == id));
    }
    w.play
        .knowledge
        .shuffle_face_down_pile(&w.zones, &exiled)
        .unwrap();
    assert!(
        !w.land_candidates(P1)
            .iter()
            .any(|l| exiled.contains(&l.object))
    );
}

/// REQ-CAST-001, REQ-ING-009. CR 201.2a, 601.2f, 602.1b.
/// Limit shared names to the controller's permanents. The phase gate
/// for a cost applies at announcement and to the actual stack object.
#[test]
fn req_cast_001_active_step_and_largest_name_group() {
    use crate::casting::{CastKind, CastRequest, CastState};
    let (mut w, source) = world(3, 1);
    own_turn(&mut w);
    let query = ValueExpressionAST::Memory("controller.mostNamedCreatures".into());
    let ctx = environment::context(P1, source);
    for (player, n) in [(P1, 2), (P2, 2), (P1, 3)] {
        w.move_card(
            w.library(P1)[0],
            ZoneKind::Battlefield,
            Some(player),
            ZoneChangeCause::Other,
        )
        .unwrap();
        assert_eq!(crate::interp::eval_value(&w, &ctx, &query).unwrap(), n);
    }
    let object = GameStartHost::hand(&w, P1)[0];
    let spell = face_mut(&mut w, object);
    spell.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{1}").unwrap());
    spell.abilities = serde_json::from_value(json!([{
        "kind":"STATIC","abilityId":"window","functionsIn":["STACK"],
        "condition":{"pred":"COMPARE","lhs":{"MEMORY":"turn.controllerEnd"},"cmp":"EQ","rhs":{"LITERAL":1}},
        "effects":[{"type":"RULE","kind":"COST_REDUCTION","objects":{"ref":"SELF"},"genericAmount":{"LITERAL":1}}]
    }])).unwrap();
    let request = CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            cast_mode: "NORMAL".into(),
            face_index: 0,
        },
    };
    assert!(w.spell_stages(&request, object).reductions.is_empty());
    w.begin_phase(Phase::Ending).unwrap();
    w.begin_step(Step::End).unwrap();
    assert_eq!(w.spell_stages(&request, object).reductions.len(), 1);
    let stack = w.put_on_stack(&request);
    assert_eq!(w.spell_stages(&request, stack).reductions.len(), 1);
}
