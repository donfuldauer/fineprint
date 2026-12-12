// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for sandbox command dispatch (REQ-API-003, S4). Black-box over the public API.

#[path = "spec_sandbox_support.rs"]
mod support;

use fineprint_core::events::{Phase, Step};
use fineprint_core::mana::{ManaType, ManaUnit};
use fineprint_core::memory::ChoiceValue;
use fineprint_core::permanent::AttachTarget;
use fineprint_core::sandbox::{
    PermanentMutation, PlayerMutation, SandboxCommand, SandboxMode, SandboxRequest,
};
use fineprint_core::state::DesignationValue;
use fineprint_core::zones::{Position, ZoneId};
use serde_json::json;
use support::{MockHost, oid, pid};

fn run_one(cmd: &SandboxCommand, sba: bool) -> MockHost {
    let mut host = MockHost::new(0);
    let mut mode = SandboxMode::<support::MockState>::with_default_capacity();
    let out = mode
        .execute(
            &mut host,
            &SandboxRequest {
                command: cmd.clone(),
                run_sba_and_triggers_after: sba,
            },
        )
        .expect("mock apply succeeds");
    assert!(out.sandboxed);
    host
}

fn assert_dispatched(cmds: &[SandboxCommand]) {
    for cmd in cmds {
        for sba in [false, true] {
            let host = run_one(cmd, sba);
            assert_eq!(
                host.applied(),
                vec![cmd.clone()],
                "passed unchanged, once: {cmd:?}"
            );
        }
    }
}

fn player_mutations() -> Vec<PlayerMutation> {
    vec![
        PlayerMutation::SetLife(-7),
        PlayerMutation::SetLife(40),
        PlayerMutation::SetCounter {
            kind: "test.kind_a".into(),
            amount: 3,
        },
        PlayerMutation::SetCounter {
            kind: "test.kind_b".into(),
            amount: 0,
        },
        PlayerMutation::SetManaPool(vec![
            ManaUnit::new(ManaType::Red, oid(5)),
            ManaUnit::new(ManaType::Colorless, oid(6)),
        ]),
        PlayerMutation::SetManaPool(vec![]),
        PlayerMutation::SetDesignation {
            key: "test.des_flag".into(),
            value: DesignationValue::Flag,
        },
        PlayerMutation::SetDesignation {
            key: "test.des_int".into(),
            value: DesignationValue::Int(9),
        },
        PlayerMutation::SetDesignation {
            key: "test.des_text".into(),
            value: DesignationValue::Text("x".into()),
        },
        PlayerMutation::ClearDesignation {
            key: "test.des_flag".into(),
        },
        PlayerMutation::ClearDesignation {
            key: "test.other".into(),
        },
        PlayerMutation::SetLandsPlayedThisTurn(0),
        PlayerMutation::SetLandsPlayedThisTurn(4),
    ]
}

fn permanent_mutations() -> Vec<PermanentMutation> {
    vec![
        PermanentMutation::SetTapped(true),
        PermanentMutation::SetTapped(false),
        PermanentMutation::SetFlipped(true),
        PermanentMutation::SetFlipped(false),
        PermanentMutation::SetFaceDown(true),
        PermanentMutation::SetFaceDown(false),
        PermanentMutation::SetPhasedOut(true),
        PermanentMutation::SetPhasedOut(false),
        PermanentMutation::SetCounter {
            kind: "test.kind_a".into(),
            amount: 2,
        },
        PermanentMutation::SetCounter {
            kind: "test.kind_b".into(),
            amount: -1,
        },
        PermanentMutation::SetDamage(0),
        PermanentMutation::SetDamage(5),
        PermanentMutation::SetDesignation {
            key: "test.des_int".into(),
            value: DesignationValue::Int(1),
        },
        PermanentMutation::SetDesignation {
            key: "test.des_flag".into(),
            value: DesignationValue::Flag,
        },
        PermanentMutation::ClearDesignation {
            key: "test.des_int".into(),
        },
        PermanentMutation::ClearDesignation {
            key: "test.none".into(),
        },
        PermanentMutation::Attach(AttachTarget::Permanent(oid(8))),
        PermanentMutation::Attach(AttachTarget::Player(pid(2))),
        PermanentMutation::Detach,
        PermanentMutation::SetController(pid(1)),
        PermanentMutation::SetController(pid(2)),
        PermanentMutation::SetTransformed(true),
        PermanentMutation::SetTransformed(false),
        PermanentMutation::Meld { partner: oid(11) },
        PermanentMutation::Meld { partner: oid(12) },
        PermanentMutation::Merge {
            onto: oid(13),
            under: true,
        },
        PermanentMutation::Merge {
            onto: oid(14),
            under: false,
        },
        PermanentMutation::SetMemoryChoice {
            key: "test.k1".into(),
            value: ChoiceValue::Number(3),
        },
        PermanentMutation::SetMemoryChoice {
            key: "test.k2".into(),
            value: ChoiceValue::Color("test.c".into()),
        },
        PermanentMutation::SetMemoryChoice {
            key: "test.k3".into(),
            value: ChoiceValue::Player(pid(2)),
        },
    ]
}

/// REQ-API-003 S4: SpawnCard is dispatched unchanged.
#[test]
fn s4_spawn_card_dispatched() {
    assert_dispatched(&[
        SandboxCommand::SpawnCard {
            card_def_id: "test.flier_2_2".into(),
            zone: ZoneId::Battlefield,
            position: Position::Top,
            owner: pid(1),
            controller: pid(1),
            face_down: false,
        },
        SandboxCommand::SpawnCard {
            card_def_id: "test.global_humility_like".into(),
            zone: ZoneId::Hand(pid(2)),
            position: Position::Index(3),
            owner: pid(2),
            controller: pid(1),
            face_down: true,
        },
    ]);
}

/// REQ-API-003 S4: MoveObject is dispatched unchanged.
#[test]
fn s4_move_object_dispatched() {
    assert_dispatched(&[
        SandboxCommand::MoveObject {
            object: oid(4),
            to: ZoneId::Graveyard(pid(1)),
            position: Position::Bottom,
            bypass_replacements: true,
            bypass_triggers: false,
        },
        SandboxCommand::MoveObject {
            object: oid(9),
            to: ZoneId::Exile,
            position: Position::Index(0),
            bypass_replacements: false,
            bypass_triggers: true,
        },
    ]);
}

/// REQ-API-003 S4: MutatePlayer is dispatched unchanged, one mutation of each variant and all
/// together.
#[test]
fn s4_mutate_player_dispatched() {
    let all = player_mutations();
    let mut cmds: Vec<SandboxCommand> = all
        .iter()
        .map(|m| SandboxCommand::MutatePlayer {
            player: pid(1),
            mutations: vec![m.clone()],
        })
        .collect();
    cmds.push(SandboxCommand::MutatePlayer {
        player: pid(2),
        mutations: all,
    });
    cmds.push(SandboxCommand::MutatePlayer {
        player: pid(2),
        mutations: vec![],
    });
    assert_dispatched(&cmds);
}

/// REQ-API-003 S4: MutatePermanent is dispatched unchanged, one mutation of each variant and all
/// together.
#[test]
fn s4_mutate_permanent_dispatched() {
    let all = permanent_mutations();
    let mut cmds: Vec<SandboxCommand> = all
        .iter()
        .map(|m| SandboxCommand::MutatePermanent {
            object: oid(3),
            mutations: vec![m.clone()],
        })
        .collect();
    cmds.push(SandboxCommand::MutatePermanent {
        object: oid(7),
        mutations: all,
    });
    cmds.push(SandboxCommand::MutatePermanent {
        object: oid(7),
        mutations: vec![],
    });
    assert_dispatched(&cmds);
}

/// REQ-API-003 S4: JumpToPhaseStep is dispatched unchanged.
#[test]
fn s4_jump_to_phase_step_dispatched() {
    assert_dispatched(&[
        SandboxCommand::JumpToPhaseStep {
            phase: Phase::Combat,
            step: Some(Step::DeclareBlockers),
            clear_stack: true,
            clear_combat: false,
        },
        SandboxCommand::JumpToPhaseStep {
            phase: Phase::PrecombatMain,
            step: None,
            clear_stack: false,
            clear_combat: true,
        },
    ]);
}

/// REQ-API-003 S4: the three Inject* commands are dispatched unchanged.
#[test]
fn s4_inject_commands_dispatched() {
    let n1 = json!({"test": "node_one", "n": 1});
    let n2 = json!({"test": ["node", "two"], "n": null});
    assert_dispatched(&[
        SandboxCommand::InjectContinuousEffect {
            node: n1.clone(),
            controller: pid(1),
            source: None,
        },
        SandboxCommand::InjectContinuousEffect {
            node: n2.clone(),
            controller: pid(2),
            source: Some(oid(5)),
        },
        SandboxCommand::InjectReplacementEffect {
            node: n1.clone(),
            controller: pid(2),
            source: Some(oid(6)),
        },
        SandboxCommand::InjectReplacementEffect {
            node: n2.clone(),
            controller: pid(1),
            source: None,
        },
        SandboxCommand::InjectTrigger {
            node: n1,
            controller: pid(1),
            source: Some(oid(7)),
        },
        SandboxCommand::InjectTrigger {
            node: n2,
            controller: pid(2),
            source: None,
        },
    ]);
}

/// REQ-API-003 S4: SetLibraryOrder and RevealTo are dispatched unchanged.
#[test]
fn s4_library_and_reveal_dispatched() {
    assert_dispatched(&[
        SandboxCommand::SetLibraryOrder {
            player: pid(1),
            order: vec![oid(3), oid(1), oid(2)],
        },
        SandboxCommand::SetLibraryOrder {
            player: pid(2),
            order: vec![],
        },
        SandboxCommand::RevealTo {
            object: oid(4),
            viewers: vec![pid(1), pid(2)],
        },
        SandboxCommand::RevealTo {
            object: oid(5),
            viewers: vec![],
        },
    ]);
}

/// REQ-API-003 S4: `apply` is never called for RewindToSnapshot, whether it succeeds or fails.
#[test]
fn s4_rewind_never_reaches_apply() {
    let mut host = MockHost::new(1);
    let mut mode = SandboxMode::<support::MockState>::with_default_capacity();
    mode.record_tick(&host);
    for (ticks, sba) in [(0usize, false), (0, true), (5, false), (usize::MAX, true)] {
        let _ = mode.execute(
            &mut host,
            &SandboxRequest {
                command: SandboxCommand::RewindToSnapshot { ticks },
                run_sba_and_triggers_after: sba,
            },
        );
    }
    assert!(host.applied().is_empty());
}

/// REQ-API-003 S4: a command sequence reaches `apply` in order, each exactly once.
#[test]
fn s4_sequence_dispatched_in_order() {
    let cmds = vec![
        support::simple_cmd(),
        SandboxCommand::SetLibraryOrder {
            player: pid(1),
            order: vec![oid(2)],
        },
        SandboxCommand::RevealTo {
            object: oid(2),
            viewers: vec![pid(2)],
        },
    ];
    let mut host = MockHost::new(0);
    let mut mode = SandboxMode::<support::MockState>::with_default_capacity();
    for c in &cmds {
        mode.execute(
            &mut host,
            &SandboxRequest {
                command: c.clone(),
                run_sba_and_triggers_after: false,
            },
        )
        .unwrap();
    }
    assert_eq!(host.applied(), cmds);
}
