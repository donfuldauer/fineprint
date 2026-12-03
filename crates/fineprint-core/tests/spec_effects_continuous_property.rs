// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Seeded property tests for the continuous-effect family of `fineprint_core::effects`
//! (`execute_continuous_instruction`, `hook_expires`; REQ-DSL-010, REQ-LAYER-003,
//! REQ-CORE-006), written from the #63 FP-061 brief only. Deterministic seeds only (R3), the
//! seeded-loop style of the sibling spec tests: (1) for random mixes of CHAR / PLAYER / RULE
//! parts, ids are issued one per part ascending in list order, one timestamp is shared, the
//! CHAR group is registered first, the other parts follow in list order, and `expire_effect`
//! is called once per id ascending; (2) `hook_expires` is never true for `Never` or
//! `WhilePredicateHolds`, and `BeginningOfNextTurnOf` expires exactly on a later turn of its
//! player, for generated events; (3) the same random effect on two fresh hosts gives identical
//! calls and hashes.

mod spec_effects_continuous_support;

use fineprint_base::ids::ObjectId;
use spec_effects_continuous_support::*;

const CASES: u64 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Char,
    Player,
    Rule,
}

fn random_effect(rng: &mut Lcg) -> (Vec<Kind>, Vec<StaticEffect>) {
    let n = rng.range(1, 6);
    let mut kinds = Vec::new();
    let mut effects = Vec::new();
    for _ in 0..n {
        let k = rng.pick(&[Kind::Char, Kind::Player, Kind::Rule]);
        kinds.push(k);
        effects.push(match k {
            Kind::Char => {
                let layer = rng.pick(&[Layer::L7c, Layer::L7b, Layer::L4]);
                let m = match layer {
                    Layer::L4 => add_subtype("TestKind"),
                    Layer::L7b => {
                        let mut m = modify_pt(1, 1);
                        m.op = "SET_PT".to_owned();
                        m
                    }
                    _ => modify_pt(rng.range(-2, 2), rng.range(-2, 2)),
                };
                char_fx(layer, DAffected::Selector(lsel(1)), m)
            }
            Kind::Player => player_fx(all_players()),
            Kind::Rule => rule_fx(),
        });
    }
    (kinds, effects)
}

fn random_duration(rng: &mut Lcg) -> DurationAST {
    rng.pick(&[
        DurationAST::UntilEndOfTurn,
        DurationAST::UntilEndOfCombat,
        DurationAST::UntilYourNextTurn,
        DurationAST::Until {
            step: StepId::End,
            whose: you(),
        },
        DurationAST::Permanent,
        DurationAST::Perpetual,
    ])
}

fn host(seed: u64) -> (CHost, ObjectId) {
    let mut h = CHost::with(2, P1, seed);
    let src = h.artifact(P1);
    let a = h.creature(P1);
    let b = h.creature(P2);
    h.layer_match(lsel(1), &[a, b]);
    (h, src)
}

/// Property 1 (REQ-DSL-010, REQ-LAYER-003; CR 611.2c, CR 613.7b): ids, timestamp, registration
/// order and expiry order for random mixed effects.
#[test]
fn prop1_ids_timestamp_order_and_expiry_req_dsl_010_req_layer_003_cr_611_2c_cr_613_7b() {
    for seed in 0..CASES {
        let mut rng = Lcg::new(0xC0_0063 + seed);
        let (kinds, effects) = random_effect(&mut rng);
        let d = random_duration(&mut rng);
        let (h, src) = host(seed);
        let r = crun(
            h,
            Entry::Continuous,
            &sctx(P1, src),
            &cce(effects, d.clone(), None),
        )
        .ok();
        let ids = r.issued_ids();
        assert_eq!(ids.len(), kinds.len(), "seed {seed}: one id per part");
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "seed {seed}: {ids:?}");
        assert_eq!(r.timestamps().len(), 1, "seed {seed}: one timestamp");
        let mut want = Vec::new();
        let chars: Vec<EffectId> = kinds
            .iter()
            .zip(&ids)
            .filter(|(k, _)| **k == Kind::Char)
            .map(|(_, id)| *id)
            .collect();
        if !chars.is_empty() {
            want.push(("G", chars));
        }
        for (k, id) in kinds.iter().zip(&ids) {
            match k {
                Kind::Player => want.push(("P", vec![*id])),
                Kind::Rule => want.push(("R", vec![*id])),
                Kind::Char => {}
            }
        }
        assert_eq!(r.registration_order(), want, "seed {seed}");
        let t = r.timestamps()[0];
        for (parts, _, _) in r.groups() {
            assert!(parts.iter().all(|(_, e)| e.timestamp == t
                && e.origin == EffectOrigin::Resolved
                && e.source == Some(src)
                && e.controller == P1));
        }
        assert!(r.player_effects().iter().all(|(_, e)| e.timestamp == t));
        assert!(r.rule_effects().iter().all(|(_, e)| e.timestamp == t));
        assert_eq!(
            r.expiries(),
            ids.iter().map(|id| (*id, d.clone())).collect::<Vec<_>>(),
            "seed {seed}"
        );
    }
}

fn random_event(rng: &mut Lcg) -> TurnEvent {
    let players = [P1, P2, P3];
    let steps = [
        StepId::Untap,
        StepId::Upkeep,
        StepId::Draw,
        StepId::BeginningOfCombat,
        StepId::EndOfCombat,
        StepId::End,
        StepId::Cleanup,
    ];
    match rng.below(6) {
        0 => TurnEvent::CleanupStep,
        1 => TurnEvent::CombatPhaseEnds,
        2 => TurnEvent::StepBegins {
            step: rng.pick(&steps),
            active_player: rng.pick(&players),
        },
        3 => TurnEvent::TurnBegins {
            player: rng.pick(&players),
            turn: rng.below(20),
        },
        4 => TurnEvent::LeftBattlefield(ObjectId::new(rng.below(8) + 1)),
        _ => TurnEvent::ControlChanged {
            object: ObjectId::new(rng.below(8) + 1),
            new_controller: if rng.coin() {
                None
            } else {
                Some(rng.pick(&players))
            },
        },
    }
}

/// Property 2 (REQ-DSL-010; CR 611.2a, CR 611.2b): for generated events, `Never` and
/// `WhilePredicateHolds` never expire; `BeginningOfNextTurnOf{p, n}` expires exactly on
/// `TurnBegins{p, t}` with `t > n`; `SourceLeavesBattlefield(o)` exactly on `LeftBattlefield(o)`.
#[test]
fn prop2_hook_expires_invariants_req_dsl_010_cr_611_2a_cr_611_2b() {
    let mut rng = Lcg::new(0x00EE_0063);
    for _ in 0..2048 {
        let ev = random_event(&mut rng);
        assert!(!hook_expires(&ExpiryHook::Never, &ev), "{ev:?}");
        assert!(
            !hook_expires(&ExpiryHook::WhilePredicateHolds(truth()), &ev),
            "{ev:?}"
        );
        let p = rng.pick(&[P1, P2, P3]);
        let n = rng.below(20);
        let want = matches!(ev, TurnEvent::TurnBegins { player, turn } if player == p && turn > n);
        assert_eq!(
            hook_expires(
                &ExpiryHook::BeginningOfNextTurnOf {
                    player: p,
                    after_turn: n
                },
                &ev
            ),
            want,
            "{ev:?} p {p:?} n {n}"
        );
        let o = ObjectId::new(rng.below(8) + 1);
        assert_eq!(
            hook_expires(&ExpiryHook::SourceLeavesBattlefield(o), &ev),
            ev == TurnEvent::LeftBattlefield(o),
            "{ev:?}"
        );
    }
}

/// Property 3 (REQ-CORE-006, REQ-DSL-010): the same random effect on two fresh identical hosts
/// gives identical recorded calls, registries and state hashes.
#[test]
fn prop3_deterministic_req_core_006_req_dsl_010() {
    for seed in 0..CASES {
        let run = || {
            let mut rng = Lcg::new(0xD0_0063 + seed);
            let (_, effects) = random_effect(&mut rng);
            let d = random_duration(&mut rng);
            let (h, src) = host(seed);
            crun(h, Entry::Continuous, &sctx(P1, src), &cce(effects, d, None)).ok()
        };
        let (a, b) = (run(), run());
        assert_eq!(a.calls(), b.calls(), "seed {seed}");
        assert_eq!(a.hash, b.hash, "seed {seed}");
    }
}
