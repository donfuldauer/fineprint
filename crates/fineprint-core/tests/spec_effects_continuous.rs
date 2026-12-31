// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the continuous-effect family of `fineprint_core::effects`
//! (`execute_continuous_instruction`, `expiry_hook`, `hook_expires`; REQ-DSL-010,
//! REQ-LAYER-003, REQ-EVENT-002, REQ-CORE-006), written from the #63 FP-061 brief only:
//! requirements 1-9 (CREATE_CONTINUOUS_EFFECT, durations and their expiry hooks,
//! CREATE_DELAYED_TRIGGER, REFLEXIVE_TRIGGER). The control-flow family is in
//! `spec_effects_flow.rs`, the property tests in `spec_effects_continuous_property.rs`. No
//! `.pzl` scenarios: the reference scenario host cannot resolve a stack object
//! (docs/DECISIONS.md, "#63 FP-061 tester - No .pzl scenarios").

mod spec_effects_continuous_support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::layers::compile_text_effect;
use fineprint_dsl::ability::AbilityBase;
use spec_effects_continuous_support::*;

fn run_c(h: CHost, c: &EvalContext, i: &Instruction) -> CRun {
    crun(h, Entry::Continuous, c, i)
}

/// A host with a source artifact (P1) and creatures `a`, `b` (P1) and `c` (P2); the layer
/// selector `lsel(1)` matches `a` and `b`.
fn board() -> (CHost, ObjectId, [ObjectId; 3]) {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    let a = h.creature(P1);
    let b = h.creature(P1);
    let c = h.creature(P2);
    h.layer_match(lsel(1), &[a, b]);
    (h, src, [a, b, c])
}

fn resolved_part(
    src: ObjectId,
    controller: PlayerId,
    ts: Timestamp,
    layer: Layer,
    affected: LAffected,
    modification: LayerModification,
) -> ContinuousEffect {
    ContinuousEffect {
        source: Some(src),
        controller,
        timestamp: ts,
        layer,
        is_cda: false,
        origin: EffectOrigin::Resolved,
        affected,
        modification,
    }
}

// ---------------------------------------------------------------------------------------------
// Durations: expiry_hook and hook_expires (requirement 5)
// ---------------------------------------------------------------------------------------------

/// Requirement 5 (REQ-DSL-010; CR 611.2a, CR 611.2b, CR 514.2, CR 500.4, CR 500.5a):
/// `expiry_hook` maps each of the nine DurationAST kinds to its pinned hook. UNTIL_YOUR_NEXT_TURN
/// takes the controller and the host's turn number; UNTIL takes the first player `whose`
/// names; WHILE_* take the source.
#[test]
fn dur1_expiry_hook_maps_all_nine_kinds_req_dsl_010_cr_611_2a_cr_514_2_cr_500_4() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    h.set_turn(7);
    let c = bind(sctx(P1, src), "p", rp(&[P2]));
    let hook = |d: DurationAST| match expiry_hook(&h, &c, &d) {
        Ok(k) => k,
        Err(e) => panic!("expiry_hook({d:?}) failed: {e:?}"),
    };
    assert_eq!(
        hook(DurationAST::UntilEndOfTurn),
        ExpiryHook::EndOfTurnCleanup
    );
    assert_eq!(
        hook(DurationAST::UntilYourNextTurn),
        ExpiryHook::BeginningOfNextTurnOf {
            player: P1,
            after_turn: 7
        }
    );
    assert_eq!(
        hook(DurationAST::UntilEndOfCombat),
        ExpiryHook::EndOfCombatPhase
    );
    assert_eq!(
        hook(DurationAST::Until {
            step: StepId::End,
            whose: psel("p"),
        }),
        ExpiryHook::BeginningOfStep {
            step: StepId::End,
            player: P2
        }
    );
    assert_eq!(
        hook(DurationAST::Until {
            step: StepId::Upkeep,
            whose: you(),
        }),
        ExpiryHook::BeginningOfStep {
            step: StepId::Upkeep,
            player: P1
        }
    );
    let pred = compare(Cmp::Ge, my_life(), lit(1));
    assert_eq!(
        hook(DurationAST::ForAsLongAs {
            predicate: pred.clone()
        }),
        ExpiryHook::WhilePredicateHolds(pred)
    );
    assert_eq!(
        hook(DurationAST::WhileSourceOnBattlefield),
        ExpiryHook::SourceLeavesBattlefield(src)
    );
    assert_eq!(
        hook(DurationAST::WhileControlledBy { player: psel("p") }),
        ExpiryHook::PlayerStopsControlling {
            player: P2,
            object: src
        }
    );
    assert_eq!(hook(DurationAST::Permanent), ExpiryHook::Never);
    assert_eq!(hook(DurationAST::Perpetual), ExpiryHook::Never);
}

/// Requirement 5 (REQ-DSL-010; CR 611.2a): UNTIL_YOUR_NEXT_TURN records the turn number the
/// effect is created on, whatever it is, for the controller of the context.
#[test]
fn dur2_until_your_next_turn_takes_turn_number_and_controller_req_dsl_010_cr_611_2a() {
    for (turn, who) in [(1u64, P1), (2, P2), (40, P2)] {
        let mut h = CHost::new();
        h.set_turn(turn);
        let got = expiry_hook(&h, &ctx(who), &DurationAST::UntilYourNextTurn).expect("hook");
        assert_eq!(
            got,
            ExpiryHook::BeginningOfNextTurnOf {
                player: who,
                after_turn: turn
            }
        );
    }
}

/// The pinned truth table of `hook_expires`, written from requirement 5 and the
/// `hook_expires` documentation.
fn expected_expiry(hook: &ExpiryHook, ev: &TurnEvent) -> bool {
    match (hook, ev) {
        (ExpiryHook::EndOfTurnCleanup, TurnEvent::CleanupStep) => true,
        (ExpiryHook::EndOfCombatPhase, TurnEvent::CombatPhaseEnds) => true,
        (
            ExpiryHook::BeginningOfStep { step, player },
            TurnEvent::StepBegins {
                step: s,
                active_player,
            },
        ) => step == s && player == active_player,
        (
            ExpiryHook::BeginningOfNextTurnOf { player, after_turn },
            TurnEvent::TurnBegins { player: p, turn },
        ) => player == p && turn > after_turn,
        (ExpiryHook::SourceLeavesBattlefield(o), TurnEvent::LeftBattlefield(l)) => o == l,
        (
            ExpiryHook::PlayerStopsControlling { player, object },
            TurnEvent::ControlChanged {
                object: o,
                new_controller,
            },
        ) => object == o && *new_controller != Some(*player),
        _ => false,
    }
}

fn sample_hooks(o1: ObjectId) -> Vec<ExpiryHook> {
    vec![
        ExpiryHook::EndOfTurnCleanup,
        ExpiryHook::EndOfCombatPhase,
        ExpiryHook::BeginningOfStep {
            step: StepId::End,
            player: P1,
        },
        ExpiryHook::BeginningOfStep {
            step: StepId::EndOfCombat,
            player: P2,
        },
        ExpiryHook::BeginningOfNextTurnOf {
            player: P1,
            after_turn: 5,
        },
        ExpiryHook::WhilePredicateHolds(truth()),
        ExpiryHook::SourceLeavesBattlefield(o1),
        ExpiryHook::PlayerStopsControlling {
            player: P1,
            object: o1,
        },
        ExpiryHook::Never,
    ]
}

fn sample_events(o1: ObjectId, o2: ObjectId) -> Vec<TurnEvent> {
    let mut v = vec![
        TurnEvent::CleanupStep,
        TurnEvent::CombatPhaseEnds,
        TurnEvent::LeftBattlefield(o1),
        TurnEvent::LeftBattlefield(o2),
    ];
    for step in [
        StepId::Upkeep,
        StepId::End,
        StepId::EndOfCombat,
        StepId::Cleanup,
    ] {
        for p in [P1, P2] {
            v.push(TurnEvent::StepBegins {
                step,
                active_player: p,
            });
        }
    }
    for p in [P1, P2] {
        for turn in [4u64, 5, 6, 9] {
            v.push(TurnEvent::TurnBegins { player: p, turn });
        }
    }
    for object in [o1, o2] {
        for nc in [None, Some(P1), Some(P2), Some(P3)] {
            v.push(TurnEvent::ControlChanged {
                object,
                new_controller: nc,
            });
        }
    }
    v
}

/// Requirement 5 (REQ-DSL-010; CR 514.2, CR 500.4, CR 500.5, CR 500.5a, CR 611.2a,
/// CR 611.2b): `hook_expires` over every sample hook x every sample event is exactly the
/// pinned table: EndOfTurnCleanup only at the cleanup step; EndOfCombatPhase only when the
/// combat phase ends (not as the end-of-combat step begins); BeginningOfStep needs the step
/// and the active player; BeginningOfNextTurnOf needs the player and a later turn number
/// (the same turn number and another player's later turn do not end it); WhilePredicateHolds
/// and Never never expire.
#[test]
fn dur3_hook_expires_truth_table_req_dsl_010_cr_514_2_cr_500_4_cr_500_5a() {
    let o1 = ObjectId::new(11);
    let o2 = ObjectId::new(12);
    for hook in sample_hooks(o1) {
        for ev in sample_events(o1, o2) {
            assert_eq!(
                hook_expires(&hook, &ev),
                expected_expiry(&hook, &ev),
                "hook {hook:?} event {ev:?}"
            );
        }
    }
}

/// Requirement 5 (REQ-DSL-010; CR 500.5a): "until end of combat" effects expire at the end of
/// the combat phase, not at the beginning of the end of combat step.
#[test]
fn dur4_end_of_combat_not_at_end_of_combat_step_req_dsl_010_cr_500_5a() {
    let h = ExpiryHook::EndOfCombatPhase;
    assert!(hook_expires(&h, &TurnEvent::CombatPhaseEnds));
    for p in [P1, P2] {
        assert!(!hook_expires(
            &h,
            &TurnEvent::StepBegins {
                step: StepId::EndOfCombat,
                active_player: p
            }
        ));
    }
    assert!(!hook_expires(&h, &TurnEvent::CleanupStep));
}

/// Requirement 5 (REQ-DSL-010; CR 611.2a; DECISIONS "UNTIL_YOUR_NEXT_TURN end point"): created
/// on the controller's own turn 4, the effect survives the opponent's turn 5 and that same
/// turn number, and ends as the controller's turn 6 begins; a skipped turn of the controller
/// (no TurnBegins) does not end it.
#[test]
fn dur5_until_your_next_turn_lasts_to_following_own_turn_req_dsl_010_cr_611_2a() {
    let mut h = CHost::new();
    h.set_turn(4);
    let hook = expiry_hook(&h, &ctx(P1), &DurationAST::UntilYourNextTurn).expect("hook");
    assert!(!hook_expires(
        &hook,
        &TurnEvent::TurnBegins {
            player: P1,
            turn: 4
        }
    ));
    assert!(!hook_expires(
        &hook,
        &TurnEvent::TurnBegins {
            player: P2,
            turn: 5
        }
    ));
    assert!(!hook_expires(&hook, &TurnEvent::CleanupStep));
    assert!(hook_expires(
        &hook,
        &TurnEvent::TurnBegins {
            player: P1,
            turn: 6
        }
    ));
    // The controller's turn 6 was skipped: the next one actually taken is turn 8.
    assert!(!hook_expires(
        &hook,
        &TurnEvent::TurnBegins {
            player: P2,
            turn: 7
        }
    ));
    assert!(hook_expires(
        &hook,
        &TurnEvent::TurnBegins {
            player: P1,
            turn: 8
        }
    ));
}

/// Requirement 5 (REQ-DSL-010; CR 611.2a): PERMANENT and PERPETUAL never end, whatever
/// happens.
#[test]
fn dur6_never_never_expires_req_dsl_010_cr_611_2a() {
    let o1 = ObjectId::new(11);
    for ev in sample_events(o1, ObjectId::new(12)) {
        assert!(!hook_expires(&ExpiryHook::Never, &ev), "{ev:?}");
        assert!(
            !hook_expires(&ExpiryHook::WhilePredicateHolds(falsity()), &ev),
            "{ev:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// CREATE_CONTINUOUS_EFFECT (requirements 1-4, 6, 7)
// ---------------------------------------------------------------------------------------------

/// Requirements 1, 2, 4 (REQ-DSL-010, REQ-LAYER-003; CR 611.2c, CR 613.6, CR 613.7b): with
/// `lockAffectedSet` absent, a CHAR part is registered once as one group through
/// `register_layer_group` with no window: a fresh id, the creation timestamp, source and
/// controller of the context, origin Resolved, `Affected::Selector` as given, the compiled
/// modification; the real registry locks it to the objects the selector matches now, so a
/// creature entering later is not affected; then `expire_effect(id, duration)`.
#[test]
fn cce1_lock_absent_registers_one_locked_group_req_dsl_010_req_layer_003_cr_611_2c() {
    for lock in [None, Some(true)] {
        let (h, src, [a, b, _c]) = board();
        let i = cce(
            vec![char_fx(
                Layer::L7c,
                DAffected::Selector(lsel(1)),
                modify_pt(1, 1),
            )],
            DurationAST::UntilEndOfTurn,
            lock,
        );
        let r = run_c(h, &sctx(P1, src), &i).ok();
        let ids = r.issued_ids();
        assert_eq!(ids.len(), 1, "one part, one id");
        let ts = r.timestamps();
        assert_eq!(ts.len(), 1, "one timestamp");
        let groups = r.groups();
        assert_eq!(groups.len(), 1, "one group");
        let (parts, window, result) = &groups[0];
        assert_eq!(*window, None);
        assert_eq!(*result, Ok(true));
        assert_eq!(
            parts,
            &vec![(
                ids[0],
                resolved_part(
                    src,
                    P1,
                    ts[0],
                    Layer::L7c,
                    LAffected::Selector(lsel(1)),
                    LayerModification::ModifyPt {
                        power: 1,
                        toughness: 1
                    }
                )
            )]
        );
        // The host's register_group locked the set now (CR 611.2c).
        let stored = r.after.layers.get(ids[0]).expect("registered");
        assert_eq!(stored.affected, LAffected::Objects([a, b].into()));
        assert_eq!(r.expiries(), vec![(ids[0], DurationAST::UntilEndOfTurn)]);
        assert!(r.player_effects().is_empty() && r.rule_effects().is_empty());
        assert!(r.batches().is_empty(), "no event");
        // A creature entering later is not in the locked set.
        let mut after = r.after.clone();
        let d = after.creature(P1);
        assert!(
            !matches!(&after.layers.get(ids[0]).expect("still").affected,
            LAffected::Objects(s) if s.contains(&d))
        );
    }
}

/// Requirements 1-4 (REQ-DSL-010, REQ-LAYER-003; CR 611.2c, CR 613.6, CR 613.7b): a mixed
/// effect [PLAYER, CHAR L4 selector, RULE, CHAR L7c sameAsLayer 4] gets one fresh id per part
/// in list order (ascending), ONE shared timestamp, the CHAR parts registered first as one
/// group (selector and SameAsLayer passed through), then the PLAYER and RULE parts in list
/// order; PLAYER locked to the players now, RULE from `rule_effect_players`; each part
/// decided independently; `expire_effect` once per id, ascending.
#[test]
fn cce2_mixed_parts_ids_timestamp_order_and_expiry_req_dsl_010_req_layer_003_cr_611_2c_cr_613_6() {
    let (mut h, src, [a, b, _]) = board();
    h.rule_players = PlayerAffected::Fixed([P2].into());
    let d = DurationAST::Until {
        step: StepId::End,
        whose: you(),
    };
    let i = cce(
        vec![
            player_fx(all_players()),
            char_fx(
                Layer::L4,
                DAffected::Selector(lsel(1)),
                add_subtype("TestKind"),
            ),
            rule_fx(),
            char_fx(
                Layer::L7c,
                DAffected::SameAsLayer(Layer::L4),
                modify_pt(2, 0),
            ),
        ],
        d.clone(),
        None,
    );
    let r = run_c(h, &sctx(P1, src), &i).ok();
    let ids = r.issued_ids();
    assert_eq!(ids.len(), 4, "one id per part");
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "ascending {ids:?}");
    let ts = r.timestamps();
    assert_eq!(
        ts.len(),
        1,
        "one timestamp for the whole effect (CR 613.7b)"
    );
    let t = ts[0];
    assert_eq!(
        r.registration_order(),
        vec![
            ("G", vec![ids[1], ids[3]]),
            ("P", vec![ids[0]]),
            ("R", vec![ids[2]]),
        ]
    );
    let groups = r.groups();
    assert_eq!(
        groups[0].0,
        vec![
            (
                ids[1],
                resolved_part(
                    src,
                    P1,
                    t,
                    Layer::L4,
                    LAffected::Selector(lsel(1)),
                    LayerModification::AddTypes {
                        supertypes: BTreeSet::new(),
                        card_types: BTreeSet::new(),
                        subtypes: ["TestKind".to_owned()].into(),
                    }
                )
            ),
            (
                ids[3],
                resolved_part(
                    src,
                    P1,
                    t,
                    Layer::L7c,
                    LAffected::SameAsLayer(Layer::L4),
                    LayerModification::ModifyPt {
                        power: 2,
                        toughness: 0
                    }
                )
            ),
        ]
    );
    assert_eq!(groups[0].1, None);
    assert_eq!(
        r.after.layers.get(ids[1]).expect("anchor").affected,
        LAffected::Objects([a, b].into())
    );
    assert_eq!(
        r.player_effects(),
        vec![(
            ids[0],
            PlayerPassEffect {
                source: Some(src),
                controller: P1,
                timestamp: t,
                origin: EffectOrigin::Resolved,
                affected: PlayerAffected::Fixed([P1, P2].into()),
                modification: Modification::new("TEST_PLAYER_OP"),
            }
        )]
    );
    assert_eq!(
        r.rule_effects(),
        vec![(
            ids[2],
            RuleEffect {
                source: Some(src),
                controller: P1,
                timestamp: t,
                origin: EffectOrigin::Resolved,
                players: PlayerAffected::Fixed([P2].into()),
                modification: RuleModification::new(RuleKind::CostIncrease),
            }
        )]
    );
    assert_eq!(
        r.expiries(),
        ids.iter().map(|id| (*id, d.clone())).collect::<Vec<_>>()
    );
}

/// Requirement 2 (REQ-DSL-010, REQ-DSL-012 context; CR 611.2c): REPLACE_TEXT_WORD is compiled
/// by the unit with `compile_text_effect`, never through `compile_modification`; any other op
/// goes through `compile_modification(layer, modification, ctx)`.
#[test]
fn cce3_replace_text_word_compiled_by_unit_req_dsl_010_req_layer_003() {
    let (h, src, _) = board();
    let ce = CharacteristicEffect {
        layer: Layer::L3,
        affected: DAffected::Selector(lsel(1)),
        modification: Modification::replace_text_word(
            RewritableCategory::ColorWord,
            "white",
            "blue",
        ),
        is_cda: None,
    };
    let want = compile_text_effect(&ce).expect("compiles");
    let i = cce(
        vec![StaticEffect::Char(ce)],
        DurationAST::UntilEndOfTurn,
        None,
    );
    let r = run_c(h, &sctx(P1, src), &i).ok();
    assert!(r.compiles().is_empty(), "no compile_modification call");
    let groups = r.groups();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].0[0].1.modification, want);
    assert_eq!(groups[0].0[0].1.layer, Layer::L3);

    let (h, src, _) = board();
    let i = cce(
        vec![char_fx(
            Layer::L7c,
            DAffected::Selector(lsel(1)),
            modify_pt(3, 3),
        )],
        DurationAST::UntilEndOfTurn,
        None,
    );
    let r = run_c(h, &sctx(P1, src), &i).ok();
    assert_eq!(r.compiles(), vec![(Layer::L7c, modify_pt(3, 3))]);
}

/// Requirement 2 (REQ-DSL-010): `is_cda` is `isCDA.unwrap_or(false)`.
#[test]
fn cce4_is_cda_defaults_false_and_passes_true_req_dsl_010_req_layer_003() {
    for (given, want) in [(None, false), (Some(false), false), (Some(true), true)] {
        let (h, src, _) = board();
        let i = cce(
            vec![StaticEffect::Char(CharacteristicEffect {
                layer: Layer::L7c,
                affected: DAffected::Selector(lsel(1)),
                modification: modify_pt(1, 0),
                is_cda: given,
            })],
            DurationAST::Permanent,
            None,
        );
        let r = run_c(h, &sctx(P1, src), &i).ok();
        assert_eq!(r.groups()[0].0[0].1.is_cda, want, "isCDA {given:?}");
    }
}

/// Requirement 2 (REQ-DSL-010, REQ-LAYER-003): a LayerError (REPLACE_TEXT_WORD outside layer
/// 3, refused by `compile_text_effect`) is a Procedure error naming "registering a continuous
/// effect"; nothing is registered and no expiry is scheduled, also for the PLAYER part after
/// it.
#[test]
fn cce5_text_compile_error_registers_nothing_req_dsl_010_req_layer_003() {
    let (h, src, _) = board();
    let i = cce(
        vec![
            char_fx(
                Layer::L4,
                DAffected::Selector(lsel(1)),
                Modification::replace_text_word(RewritableCategory::ColorWord, "white", "blue"),
            ),
            player_fx(all_players()),
        ],
        DurationAST::UntilEndOfTurn,
        None,
    );
    let r = run_c(h, &sctx(P1, src), &i);
    let msg = r.procedure_error();
    assert!(msg.contains("registering a continuous effect"), "{msg}");
    assert!(r.groups().is_empty(), "{:?}", r.groups());
    assert!(r.player_effects().is_empty() && r.rule_effects().is_empty());
    assert!(r.expiries().is_empty());
    assert!(r.after.layers.is_empty() && r.after.post.is_empty());
}

/// Requirement 2 (REQ-DSL-010, REQ-LAYER-003; CR 613.6): a layer-registry refusal (a
/// sameAsLayer part with no anchor, `LayerError::BadLink`) is a Procedure error naming
/// "registering a continuous effect": all or nothing, no PLAYER/RULE registration, no expiry.
#[test]
fn cce6_registry_error_registers_nothing_req_dsl_010_req_layer_003_cr_613_6() {
    let (h, src, _) = board();
    let i = cce(
        vec![
            char_fx(Layer::L7c, DAffected::Selector(lsel(1)), modify_pt(1, 1)),
            char_fx(
                Layer::L7c,
                DAffected::SameAsLayer(Layer::L4),
                modify_pt(1, 1),
            ),
            rule_fx(),
        ],
        DurationAST::UntilEndOfTurn,
        None,
    );
    let r = run_c(h, &sctx(P1, src), &i);
    let msg = r.procedure_error();
    assert!(msg.contains("registering a continuous effect"), "{msg}");
    assert!(r.player_effects().is_empty() && r.rule_effects().is_empty());
    assert!(r.expiries().is_empty());
    assert!(r.after.layers.is_empty() && r.after.post.is_empty());
}

/// Requirement 3 (REQ-DSL-010, REQ-LAYER-003; CR 611.2c): a PLAYER part is locked to the
/// players its selector names now (`PlayerAffected::Fixed`) when the lock is absent or true,
/// and keeps its selector when `lockAffectedSet` is false.
#[test]
fn cce7_player_part_lock_fixed_or_selector_req_dsl_010_req_layer_003_cr_611_2c() {
    for (lock, want) in [
        (None, PlayerAffected::Fixed([P1, P2, P3].into())),
        (Some(true), PlayerAffected::Fixed([P1, P2, P3].into())),
        (Some(false), PlayerAffected::Selector(all_players())),
    ] {
        let mut h = CHost::three(P2);
        let src = h.artifact(P1);
        let i = cce(
            vec![player_fx(all_players())],
            DurationAST::UntilEndOfTurn,
            lock,
        );
        let r = run_c(h, &sctx(P1, src), &i).ok();
        let pe = r.player_effects();
        assert_eq!(pe.len(), 1, "lock {lock:?}");
        assert_eq!(pe[0].1.affected, want, "lock {lock:?}");
        assert!(r.groups().is_empty());
    }
    // Locked to the players named now: a selector naming one bound player.
    let mut h = CHost::new();
    let src = h.artifact(P1);
    let c = bind(sctx(P1, src), "p", rp(&[P2]));
    let r = run_c(
        h,
        &c,
        &cce(vec![player_fx(psel("p"))], DurationAST::Permanent, None),
    )
    .ok();
    assert_eq!(
        r.player_effects()[0].1.affected,
        PlayerAffected::Fixed([P2].into())
    );
}

/// Requirement 3 (REQ-DSL-010, REQ-LAYER-003; CR 611.2c "can affect objects that weren't
/// affected when that continuous effect began"): a RULE part is never locked: its players are
/// exactly what `rule_effect_players` returned, with the lock absent, true or false.
#[test]
fn cce8_rule_part_never_locked_req_dsl_010_req_layer_003_cr_611_2c() {
    for given in [
        PlayerAffected::Selector(all_players()),
        PlayerAffected::Fixed([P2].into()),
    ] {
        for lock in [None, Some(true), Some(false)] {
            let mut h = CHost::new();
            h.rule_players = given.clone();
            let src = h.artifact(P1);
            let r = run_c(
                h,
                &sctx(P1, src),
                &cce(vec![rule_fx()], DurationAST::UntilEndOfTurn, lock),
            )
            .ok();
            let re = r.rule_effects();
            assert_eq!(re.len(), 1);
            assert_eq!(re[0].1.players, given, "lock {lock:?}");
            assert_eq!(
                re[0].1.modification,
                RuleModification::new(RuleKind::CostIncrease)
            );
            assert!(
                r.calls()
                    .contains(&CCall::RulePlayers(RuleModification::new(
                        RuleKind::CostIncrease
                    )))
            );
        }
    }
}

/// Requirement 4 (REQ-DSL-010; CR 611.2a): PERMANENT and PERPETUAL effects still get
/// `expire_effect(id, duration)` with their own duration, once per id ascending.
#[test]
fn cce9_permanent_and_perpetual_still_expire_effect_req_dsl_010_cr_611_2a() {
    for d in [DurationAST::Permanent, DurationAST::Perpetual] {
        let (h, src, _) = board();
        let i = cce(
            vec![
                char_fx(Layer::L7c, DAffected::Selector(lsel(1)), modify_pt(1, 1)),
                rule_fx(),
            ],
            d.clone(),
            None,
        );
        let r = run_c(h, &sctx(P1, src), &i).ok();
        let ids = r.issued_ids();
        assert_eq!(r.expiries(), vec![(ids[0], d.clone()), (ids[1], d.clone())]);
    }
}

/// Requirement 4 (REQ-DSL-010): every duration kind that registers schedules
/// `expire_effect(id, duration)` with that exact duration.
#[test]
fn cce10_every_registering_duration_is_scheduled_req_dsl_010_cr_611_2a() {
    for d in all_durations() {
        let (h, src, _) = board();
        let i = cce(
            vec![char_fx(
                Layer::L7c,
                DAffected::Selector(lsel(1)),
                modify_pt(1, 1),
            )],
            d.clone(),
            None,
        );
        let r = run_c(h, &sctx(P1, src), &i).ok();
        let ids = r.issued_ids();
        assert_eq!(r.expiries(), vec![(ids[0], d.clone())], "{d:?}");
    }
}

fn window(starts: bool) -> ForAsLongAsWindow {
    ForAsLongAsWindow {
        starts,
        ended_before_first_application: false,
        begins_again: false,
    }
}

/// Asserts the FOR_AS_LONG_AS-family run did nothing: any layer group came with a window that
/// does not start, nothing was registered and no expiry was scheduled (CR 611.2b).
fn assert_does_nothing(r: &CRun) {
    for (_, w, _) in r.groups() {
        assert_eq!(
            w,
            Some(window(false)),
            "a group must carry a non-starting window"
        );
    }
    assert!(r.after.layers.is_empty(), "nothing registered");
    assert!(r.player_effects().is_empty() && r.rule_effects().is_empty());
    assert!(r.after.post.is_empty());
    assert!(r.expiries().is_empty(), "no expiry: {:?}", r.expiries());
}

/// Asserts the FOR_AS_LONG_AS-family run registered the CHAR group with a starting window and
/// scheduled its expiry.
fn assert_registers_with_window(r: &CRun, d: &DurationAST) {
    let groups = r.groups();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].1, Some(window(true)));
    assert_eq!(groups[0].2, Ok(true));
    let ids = r.issued_ids();
    assert!(r.after.layers.get(ids[0]).is_some(), "registered");
    assert_eq!(r.expiries(), vec![(ids[0], d.clone())]);
}

fn one_char() -> Vec<StaticEffect> {
    vec![char_fx(
        Layer::L7c,
        DAffected::Selector(lsel(1)),
        modify_pt(1, 1),
    )]
}

/// Requirement 6 (REQ-DSL-010, REQ-LAYER-003; CR 611.2b "If the 'for as long as' duration
/// never starts, the effect does nothing"): FOR_AS_LONG_AS evaluates its predicate now with the
/// controller as subject: false = the window does not start, nothing registered, no expiry;
/// true = registered with `{starts: true, ended_before_first_application: false,
/// begins_again: false}`.
#[test]
fn cce11_for_as_long_as_predicate_window_req_dsl_010_req_layer_003_cr_611_2b() {
    let no = DurationAST::ForAsLongAs {
        predicate: compare(Cmp::Ge, my_life(), lit(100)),
    };
    let (h, src, _) = board();
    let r = run_c(h, &sctx(P1, src), &cce(one_char(), no, None)).ok();
    assert_does_nothing(&r);

    let yes = DurationAST::ForAsLongAs {
        predicate: compare(Cmp::Ge, my_life(), lit(1)),
    };
    let (h, src, _) = board();
    let r = run_c(h, &sctx(P1, src), &cce(one_char(), yes.clone(), None)).ok();
    assert_registers_with_window(&r, &yes);

    // The controller is the predicate's subject: "SAME_AS ACTIVE_PLAYER" holds for P1 only.
    let me_active = DurationAST::ForAsLongAs {
        predicate: PredicateAST::SameAs {
            reference: ReferenceAST::ActivePlayer,
        },
    };
    let (h, src, _) = board();
    let r = run_c(h, &sctx(P1, src), &cce(one_char(), me_active.clone(), None)).ok();
    assert_registers_with_window(&r, &me_active);
    let (h, src, _) = board();
    let r = run_c(h, &sctx(P2, src), &cce(one_char(), me_active, None)).ok();
    assert_does_nothing(&r);
}

/// Requirement 6 (REQ-DSL-010; CR 611.2b): a non-CHAR part of a FOR_AS_LONG_AS effect whose
/// condition does not hold now is not registered and gets no expiry.
#[test]
fn cce12_for_as_long_as_false_skips_player_and_rule_parts_req_dsl_010_cr_611_2b() {
    let no = DurationAST::ForAsLongAs {
        predicate: falsity(),
    };
    let (h, src, _) = board();
    let r = run_c(
        h,
        &sctx(P1, src),
        &cce(vec![player_fx(all_players()), rule_fx()], no, None),
    )
    .ok();
    assert_does_nothing(&r);
    let (h, src, _) = board();
    let yes = DurationAST::ForAsLongAs { predicate: truth() };
    let r = run_c(
        h,
        &sctx(P1, src),
        &cce(vec![player_fx(all_players()), rule_fx()], yes.clone(), None),
    )
    .ok();
    let ids = r.issued_ids();
    assert_eq!(r.player_effects().len(), 1);
    assert_eq!(r.rule_effects().len(), 1);
    assert_eq!(r.expiries(), vec![(ids[0], yes.clone()), (ids[1], yes)]);
}

/// Requirement 6 (REQ-DSL-010; CR 611.2b): WHILE_SOURCE_ON_BATTLEFIELD starts iff the source
/// is on the battlefield now.
#[test]
fn cce13_while_source_on_battlefield_window_req_dsl_010_cr_611_2b() {
    let d = DurationAST::WhileSourceOnBattlefield;
    let (h, src, _) = board();
    let r = run_c(h, &sctx(P1, src), &cce(one_char(), d.clone(), None)).ok();
    assert_registers_with_window(&r, &d);

    let (mut h, src, _) = board();
    h.kill(src, ZoneKind::Graveyard);
    let r = run_c(h, &sctx(P1, src), &cce(one_char(), d, None)).ok();
    assert_does_nothing(&r);
}

/// Requirement 6 (REQ-DSL-010; CR 611.2b): WHILE_CONTROLLED_BY{player} starts iff the source's
/// controller is that player now.
#[test]
fn cce14_while_controlled_by_window_req_dsl_010_cr_611_2b() {
    let d = DurationAST::WhileControlledBy { player: you() };
    let (h, src, _) = board();
    let r = run_c(h, &sctx(P1, src), &cce(one_char(), d.clone(), None)).ok();
    assert_registers_with_window(&r, &d);

    let (mut h, src, _) = board();
    h.set_controller(src, P2);
    let r = run_c(h, &sctx(P1, src), &cce(one_char(), d, None)).ok();
    assert_does_nothing(&r);

    let d2 = DurationAST::WhileControlledBy { player: psel("p") };
    let (h, src, _) = board();
    let c = bind(sctx(P1, src), "p", rp(&[P2]));
    let r = run_c(h, &c, &cce(one_char(), d2, None)).ok();
    assert_does_nothing(&r);
}

/// Requirement 6 (REQ-DSL-010): WHILE_SOURCE_ON_BATTLEFIELD and WHILE_CONTROLLED_BY without a
/// source are a Procedure error mentioning "needs a source"; nothing is done.
#[test]
fn cce15_while_durations_need_a_source_req_dsl_010() {
    for d in [
        DurationAST::WhileSourceOnBattlefield,
        DurationAST::WhileControlledBy { player: you() },
    ] {
        let (h, _, _) = board();
        let r = run_c(h, &ctx(P1), &cce(one_char(), d.clone(), None));
        let msg = r.procedure_error();
        assert!(msg.contains("needs a source"), "{d:?}: {msg}");
        assert!(r.after.layers.is_empty());
        assert!(r.expiries().is_empty());
        r.assert_nothing_done();
    }
}

/// Requirement 1 (REQ-DSL-010; CR 611.2d, CR 608.2h): values are evaluated once, when the
/// effect is created: each non-text CHAR part is compiled exactly once, its value read once,
/// and the registered modification holds the value of that moment; X comes from the context.
#[test]
fn cce16_values_evaluated_once_at_creation_req_dsl_010_cr_611_2d_cr_608_2h() {
    let (h, src, _) = board();
    let mut m = Modification::new("MODIFY_PT");
    m.power = Some(PtValue::Expr(my_life()));
    m.toughness = Some(PtValue::Int(0));
    let i = cce(
        vec![char_fx(Layer::L7c, DAffected::Selector(lsel(1)), m.clone())],
        DurationAST::UntilEndOfTurn,
        None,
    );
    let r = run_c(h, &sctx(P1, src), &i).ok();
    assert_eq!(r.compiles(), vec![(Layer::L7c, m)]);
    assert_eq!(r.stat_reads(), 1, "the life total is read once");
    let ids = r.issued_ids();
    assert_eq!(
        r.after.layers.get(ids[0]).expect("registered").modification,
        LayerModification::ModifyPt {
            power: 20,
            toughness: 0
        }
    );

    let (h, src, _) = board();
    let mut m = Modification::new("MODIFY_PT");
    m.power = Some(PtValue::Expr(ValueExpressionAST::X));
    m.toughness = Some(PtValue::Expr(ValueExpressionAST::X));
    let mut c = sctx(P1, src);
    c.x = Some(3);
    let r = run_c(
        h,
        &c,
        &cce(
            vec![char_fx(Layer::L7c, DAffected::Selector(lsel(1)), m)],
            DurationAST::UntilEndOfTurn,
            None,
        ),
    )
    .ok();
    assert_eq!(r.compiles().len(), 1);
    assert_eq!(
        r.groups()[0].0[0].1.modification,
        LayerModification::ModifyPt {
            power: 3,
            toughness: 3
        }
    );
}

/// Requirement 7 (REQ-DSL-010; recorded decision): when `duration_already_ended` is true for a
/// non-FOR_AS_LONG_AS kind the effect does nothing; for FOR_AS_LONG_AS it is not consulted.
#[test]
fn cce17_duration_already_ended_does_nothing_req_dsl_010_cr_611_2a() {
    for d in [
        DurationAST::UntilEndOfTurn,
        DurationAST::UntilEndOfCombat,
        DurationAST::Until {
            step: StepId::End,
            whose: you(),
        },
        DurationAST::UntilYourNextTurn,
    ] {
        let (mut h, src, _) = board();
        h.s.duration_ended = true;
        let r = run_c(
            h,
            &sctx(P1, src),
            &cce(
                vec![
                    char_fx(Layer::L7c, DAffected::Selector(lsel(1)), modify_pt(1, 1)),
                    player_fx(all_players()),
                ],
                d.clone(),
                None,
            ),
        );
        assert!(r.out.is_ok(), "{d:?}: {:?}", r.out);
        assert!(r.groups().is_empty(), "{d:?}");
        assert!(r.player_effects().is_empty(), "{d:?}");
        assert!(r.expiries().is_empty(), "{d:?}");
        assert!(r.after.layers.is_empty() && r.after.post.is_empty());
    }
    let (mut h, src, _) = board();
    h.s.duration_ended = true;
    let d = DurationAST::ForAsLongAs { predicate: truth() };
    let r = run_c(h, &sctx(P1, src), &cce(one_char(), d.clone(), None)).ok();
    assert_registers_with_window(&r, &d);
}

/// Common (REQ-DSL-010): an instruction of another family is rejected with the pinned message
/// and nothing is done.
#[test]
fn cce18_wrong_family_req_dsl_010() {
    let (h, src, _) = board();
    let r = run_c(h, &sctx(P1, src), &draw1());
    assert_eq!(
        r.procedure_error(),
        "wrong instruction family: DRAW is not a continuous instruction"
    );
    r.assert_nothing_done();
    for i in [
        Instruction::If {
            cond: truth(),
            then: vec![gain(1)],
            otherwise: None,
        },
        gain(1),
        Instruction::Remember {
            key: "k".to_owned(),
            into: MemoryStore::Memory,
            source: RememberSource::Value(lit(1)),
        },
    ] {
        let (h, src, _) = board();
        let r = run_c(h, &sctx(P1, src), &i);
        let msg = r.procedure_error();
        assert_eq!(
            msg,
            format!(
                "wrong instruction family: {} is not a continuous instruction",
                i.name()
            )
        );
        r.assert_nothing_done();
    }
}

/// Requirement 19, REQ-CORE-006: the same instruction on two fresh identical hosts gives the
/// identical recorded calls, registries and state hash.
#[test]
fn cce19_deterministic_on_fresh_hosts_req_core_006_req_dsl_010() {
    let make = || {
        let (h, src, _) = board();
        let i = cce(
            vec![
                player_fx(all_players()),
                char_fx(
                    Layer::L4,
                    DAffected::Selector(lsel(1)),
                    add_subtype("TestKind"),
                ),
                rule_fx(),
                char_fx(
                    Layer::L7c,
                    DAffected::SameAsLayer(Layer::L4),
                    modify_pt(1, 1),
                ),
            ],
            DurationAST::UntilYourNextTurn,
            None,
        );
        run_c(h, &sctx(P1, src), &i).ok()
    };
    let (a, b) = (make(), make());
    assert_eq!(a.calls(), b.calls());
    assert_eq!(a.hash, b.hash);
    assert_eq!(a.after.layers, b.after.layers);
    assert_eq!(a.after.post, b.after.post);
}

// ---------------------------------------------------------------------------------------------
// CREATE_DELAYED_TRIGGER (requirement 8)
// ---------------------------------------------------------------------------------------------

fn end_trigger() -> Trigger {
    Trigger::PhaseStep {
        step: StepId::End,
        whose: you(),
    }
}

fn delayed_ability(trigger: Trigger, effect: Vec<Instruction>) -> TriggeredAbilityAST {
    TriggeredAbilityAST {
        base: AbilityBase::new("delayed"),
        trigger,
        intervening_if: None,
        optional: None,
        limit: None,
        targets: None,
        modes: None,
        effect,
    }
}

fn delayed_calls(r: &CRun) -> Vec<CCall> {
    r.calls()
        .into_iter()
        .filter(|c| matches!(c, CCall::Delayed { .. }))
        .collect()
}

/// Requirement 8 (REQ-DSL-010, REQ-EVENT-002; CR 603.7, CR 603.7a, CR 603.7d, CR 603.7e):
/// captures are taken now in the map's own order, each selection in ascending ObjectId: the
/// first under `name`, the k-th under `name#k`; an empty selection stores nothing. The source
/// and controller are the context's; `oneShot` is passed through; the ability is built from
/// the trigger and effect unchanged; the effect list is NOT run at creation.
#[test]
fn dt1_captures_source_controller_one_shot_req_dsl_010_req_event_002_cr_603_7d_cr_603_7e() {
    for one_shot in [true, false] {
        let mut h = CHost::new();
        let src = h.artifact(P2);
        let o1 = h.creature(P1);
        let o2 = h.creature(P2);
        let o3 = h.creature(P1);
        let c = bind(
            bind(bind(sctx(P2, src), "x", ro(&[o3, o1])), "y", vec![]),
            "z",
            ro(&[o2]),
        );
        let effect = vec![gain(5), draw1()];
        let captures: BTreeMap<String, ObjectSelectorAST> = [
            ("$a".to_owned(), sel("x")),
            ("$b".to_owned(), sel("y")),
            ("$c".to_owned(), sel("z")),
        ]
        .into();
        let i = Instruction::CreateDelayedTrigger {
            terms: None,
            targets: None,
            trigger: end_trigger(),
            effect: effect.clone(),
            captures: Some(captures),
            one_shot,
            this_turn: None,
            duration: None,
        };
        let r = run_c(h, &c, &i).ok();
        let want_captured: BTreeMap<String, EventField> = [
            ("$a".to_owned(), EventField::Object(o1)),
            ("$a#1".to_owned(), EventField::Object(o3)),
            ("$c".to_owned(), EventField::Object(o2)),
        ]
        .into();
        assert_eq!(
            delayed_calls(&r),
            vec![CCall::Delayed {
                source: src,
                controller: P2,
                ability: delayed_ability(end_trigger(), effect.clone()),
                captured: want_captured,
                one_shot,
            }]
        );
        assert!(r.nested().is_empty(), "the delayed effect is not run now");
        assert!(r.batches().is_empty(), "no event at creation");
        assert_eq!(r.after.delayed.len(), 1, "registered in the store");
    }
}

/// Requirement 8 (REQ-DSL-010, REQ-EVENT-002): with no captures, nothing is captured; an event
/// trigger is passed through unchanged.
#[test]
fn dt2_no_captures_and_event_trigger_passed_through_req_dsl_010_req_event_002_cr_603_7() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    let trig = Trigger::State(truth());
    let i = Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: trig.clone(),
        effect: vec![gain(2)],
        captures: None,
        one_shot: true,
        this_turn: None,
        duration: None,
    };
    let r = run_c(h, &sctx(P1, src), &i).ok();
    assert_eq!(
        delayed_calls(&r),
        vec![CCall::Delayed {
            source: src,
            controller: P1,
            ability: delayed_ability(trig, vec![gain(2)]),
            captured: BTreeMap::new(),
            one_shot: true,
        }]
    );
}

/// Requirement 8 (REQ-DSL-010): without a source, CREATE_DELAYED_TRIGGER is the pinned
/// Procedure error and nothing is registered.
#[test]
fn dt3_needs_a_source_req_dsl_010_cr_603_7d() {
    let h = CHost::new();
    let i = Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: end_trigger(),
        effect: vec![gain(1)],
        captures: None,
        one_shot: true,
        this_turn: None,
        duration: None,
    };
    let r = run_c(h, &ctx(P1), &i);
    assert_eq!(r.procedure_error(), "CREATE_DELAYED_TRIGGER needs a source");
    r.assert_nothing_done();
    assert!(r.after.delayed.is_empty());
}

/// Requirement 8 (REQ-DSL-010, REQ-EVENT-002; CR 603.7c, CR 400.7): a capture holds the
/// object's id at creation; when the object later changes zones it becomes a new object with a
/// new id, and the stored capture is not re-resolved.
#[test]
fn dt4_capture_keeps_old_id_after_zone_change_req_dsl_010_req_event_002_cr_603_7c_cr_400_7() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    let o1 = h.creature(P1);
    let c = bind(sctx(P1, src), "x", ro(&[o1]));
    let i = Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: end_trigger(),
        effect: vec![gain(1)],
        captures: Some([("$t".to_owned(), sel("x"))].into()),
        one_shot: true,
        this_turn: None,
        duration: None,
    };
    let r = run_c(h, &c, &i).ok();
    let mut after = r.after.clone();
    let new_id = after.kill(o1, ZoneKind::Graveyard);
    assert_ne!(new_id, o1, "a zone change makes a new object (CR 400.7)");
    match &delayed_calls(&r)[0] {
        CCall::Delayed { captured, .. } => {
            assert_eq!(captured.get("$t"), Some(&EventField::Object(o1)));
            assert_eq!(captured.len(), 1);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(after.calls(), r.after.calls(), "nothing re-resolved later");
}

// ---------------------------------------------------------------------------------------------
// REFLEXIVE_TRIGGER (requirement 9)
// ---------------------------------------------------------------------------------------------

fn reflexive(if_taken: Vec<Instruction>, effect: Vec<Instruction>) -> Instruction {
    Instruction::ReflexiveTrigger {
        payment: None,
        modes: None,
        targets: None,
        if_action_taken: if_taken,
        effect,
    }
}

/// The relevant reflexive seam calls of a run, in order.
fn reflexive_calls(r: &CRun) -> Vec<CCall> {
    r.calls()
        .into_iter()
        .filter(|c| {
            matches!(
                c,
                CCall::EventMark(_) | CCall::Nested(..) | CCall::Occurrences(..) | CCall::Queue(_)
            )
        })
        .collect()
}

/// Requirement 9 (REQ-DSL-010, REQ-EVENT-002; CR 603.12, CR 603.12a): the event mark is read
/// first; `ifActionTaken` runs in order through `execute_nested`; then
/// `action_occurrences_since(mark, ifActionTaken)`; n = 2 occurrences queue 2 pending triggers
/// of origin Reflexive with the context's controller and source and empty bindings. The
/// reflexive effect itself is not run here.
#[test]
fn rt1_reflexive_two_occurrences_queue_two_req_dsl_010_req_event_002_cr_603_12_cr_603_12a() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    h.occurrences = Some(2);
    let mark0 = h.s.h.emitted.len() as u64;
    let taken = vec![gain(1), gain(2)];
    let i = reflexive(taken.clone(), vec![gain(5)]);
    let r = run_c(h, &sctx(P1, src), &i).ok();
    assert_eq!(
        r.life_changes(),
        vec![(P1, 1), (P1, 2)],
        "ifActionTaken ran, in order"
    );
    let calls = reflexive_calls(&r);
    assert_eq!(calls.len(), 5, "{calls:?}");
    assert_eq!(calls[0], CCall::EventMark(mark0));
    assert!(matches!(&calls[1], CCall::Nested(ins, _) if *ins == gain(1)));
    assert!(matches!(&calls[2], CCall::Nested(ins, _) if *ins == gain(2)));
    assert_eq!(calls[3], CCall::Occurrences(mark0, taken, 2));
    match &calls[4] {
        CCall::Queue(ts) => {
            assert_eq!(ts.len(), 2);
            for t in ts {
                assert_eq!(t.origin, TriggerOrigin::Reflexive);
                assert_eq!(t.controller, P1);
                assert_eq!(t.source, Some(src));
                assert!(t.bindings.is_empty());
            }
        }
        other => panic!("expected the queue call, got {other:?}"),
    }
    assert_eq!(
        r.life_changes(),
        vec![(P1, 1), (P1, 2)],
        "only ifActionTaken ran"
    );
    assert_eq!(r.after.queued.len(), 2);
}

/// Requirement 9 (REQ-DSL-010, REQ-EVENT-002; CR 603.12a): zero occurrences queue nothing and
/// `queue_triggers` is not called.
#[test]
fn rt2_zero_occurrences_no_queue_call_req_dsl_010_req_event_002_cr_603_12a() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    h.occurrences = Some(0);
    let r = run_c(h, &sctx(P1, src), &reflexive(vec![gain(1)], vec![gain(5)])).ok();
    assert!(
        !r.calls().iter().any(|c| matches!(c, CCall::Queue(_))),
        "{:?}",
        r.calls()
    );
    assert!(r.after.queued.is_empty());
    assert_eq!(r.nested().len(), 1);
}

/// Requirement 9 (REQ-DSL-010, REQ-EVENT-002; CR 603.12): the mark is read BEFORE
/// `ifActionTaken` runs, so the actions it performs are counted (the host counts the events
/// emitted since the mark: two life gains = two triggers).
#[test]
fn rt3_mark_read_before_actions_counts_them_req_dsl_010_req_event_002_cr_603_12() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    h.occurrences = None;
    let r = run_c(
        h,
        &sctx(P1, src),
        &reflexive(vec![gain(1), gain(3)], vec![gain(5)]),
    )
    .ok();
    assert_eq!(r.after.queued.len(), 2);
}

/// Requirement 9 (REQ-DSL-010): REFLEXIVE_TRIGGER needs a source (as CREATE_DELAYED_TRIGGER):
/// a Procedure error mentioning "needs a source", nothing queued.
#[test]
fn rt4_reflexive_needs_a_source_req_dsl_010_cr_603_12() {
    let mut h = CHost::new();
    h.occurrences = Some(1);
    let r = run_c(h, &ctx(P1), &reflexive(vec![gain(1)], vec![gain(5)]));
    let msg = r.procedure_error();
    assert!(msg.contains("needs a source"), "{msg}");
    assert!(r.after.queued.is_empty());
}

/// Requirement 9 (REQ-DSL-010): a failing nested `ifActionTaken` instruction propagates
/// unchanged and nothing is queued.
#[test]
fn rt5_nested_failure_propagates_req_dsl_010_cr_603_12() {
    let mut h = CHost::new();
    let src = h.artifact(P1);
    h.occurrences = Some(3);
    let bad = native();
    let r = run_c(h, &sctx(P1, src), &reflexive(vec![bad], vec![gain(5)]));
    assert!(r.out.is_err(), "{:?}", r.out);
    assert!(r.after.queued.is_empty());
}
