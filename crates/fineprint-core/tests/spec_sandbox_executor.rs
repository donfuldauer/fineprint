// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the sandbox executor (REQ-API-003, REQ-CORE-005 for the snapshot store use):
//! the sticky flag, SBA-after, all-or-nothing, rewind, determinism. Black-box, public API only.

#[path = "spec_sandbox_support.rs"]
mod support;

use fineprint_core::sandbox::{
    DEFAULT_SNAPSHOT_CAPACITY, SandboxCommand, SandboxError, SandboxMode, SandboxOutcome,
    SandboxRequest,
};
use fineprint_core::txn::SnapshotError;
use support::{Ev, Lcg, MockHost, MockState, oid, pid, simple_cmd};

type Mode = SandboxMode<MockState>;

fn req(command: SandboxCommand, sba: bool) -> SandboxRequest {
    SandboxRequest {
        command,
        run_sba_and_triggers_after: sba,
    }
}

fn rewind(ticks: usize, sba: bool) -> SandboxRequest {
    req(SandboxCommand::RewindToSnapshot { ticks }, sba)
}

fn st(counter: i64, scratch: i64) -> MockState {
    MockState { counter, scratch }
}

/// Record ticks at counters 1, 2, 3 (latest = 3); leaves the host at counter 3.
fn three_ticks(mode: &mut Mode, host: &mut MockHost) {
    for c in 1..=3 {
        host.state.counter = c;
        mode.record_tick(host);
    }
}

// ---------------------------------------------------------------- S1

/// REQ-API-003 S1: a fresh mode is not sandboxed and holds nothing.
#[test]
fn s1_fresh_mode() {
    let mode = Mode::new(4).unwrap();
    assert!(!mode.sandboxed());
    assert_eq!(mode.snapshots_held(), 0);
}

/// REQ-API-003 S1: record_tick takes one host snapshot, adds one, and does not set the flag.
#[test]
fn s1_record_tick_adds_one_and_keeps_flag_low() {
    let host = MockHost::new(1);
    let mut mode = Mode::new(4).unwrap();
    mode.record_tick(&host);
    assert_eq!(host.snapshots_taken(), 1);
    assert_eq!(mode.snapshots_held(), 1);
    assert!(!mode.sandboxed());
    mode.record_tick(&host);
    assert_eq!(host.snapshots_taken(), 2);
    assert_eq!(mode.snapshots_held(), 2);
    assert!(!mode.sandboxed());
}

/// REQ-API-003 S1: capacity 3, 5 ticks, 3 held; the oldest are dropped.
#[test]
fn s1_capacity_bounds_held() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(3).unwrap();
    for c in 1..=5 {
        host.state.counter = c;
        mode.record_tick(&host);
        assert!(mode.snapshots_held() <= 3);
    }
    assert_eq!(mode.snapshots_held(), 3);
    // Oldest dropped: the oldest survivor is counter 3 (3, 4, 5 held).
    host.state.counter = 99;
    mode.execute(&mut host, &rewind(2, false)).unwrap();
    assert_eq!(host.state.counter, 3);
}

// ---------------------------------------------------------------- S2

/// REQ-API-003 S2: zero capacity is rejected with the snapshot store's error.
#[test]
fn s2_zero_capacity() {
    assert!(matches!(
        Mode::new(0),
        Err(SandboxError::Snapshot(SnapshotError::ZeroCapacity))
    ));
}

/// REQ-API-003 S2: the default capacity holds DEFAULT_SNAPSHOT_CAPACITY snapshots.
#[test]
fn s2_default_capacity() {
    let host = MockHost::new(0);
    let mut mode = Mode::with_default_capacity();
    assert!(!mode.sandboxed());
    for _ in 0..DEFAULT_SNAPSHOT_CAPACITY + 5 {
        mode.record_tick(&host);
        assert!(mode.snapshots_held() <= DEFAULT_SNAPSHOT_CAPACITY);
    }
    assert_eq!(mode.snapshots_held(), DEFAULT_SNAPSHOT_CAPACITY);
}

// ---------------------------------------------------------------- S3

/// REQ-API-003 S3: the flag latches after a successful command.
#[test]
fn s3_latches_on_success() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(4).unwrap();
    let out = mode.execute(&mut host, &req(simple_cmd(), false)).unwrap();
    assert!(out.sandboxed);
    assert!(mode.sandboxed());
}

/// REQ-API-003 S3: the flag latches after a failing apply.
#[test]
fn s3_latches_on_apply_failure() {
    let mut host = MockHost::new(0);
    host.apply_error = Some(SandboxError::Rejected("no".into()));
    let mut mode = Mode::new(4).unwrap();
    assert!(mode.execute(&mut host, &req(simple_cmd(), false)).is_err());
    assert!(mode.sandboxed());
}

/// REQ-API-003 S3: the flag latches after a failing rewind.
#[test]
fn s3_latches_on_failed_rewind() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(4).unwrap();
    let err = mode.execute(&mut host, &rewind(0, false)).unwrap_err();
    assert!(matches!(
        err,
        SandboxError::Snapshot(SnapshotError::NotEnoughSnapshots { .. })
    ));
    assert!(mode.sandboxed());
}

/// REQ-API-003 S3: restoring a snapshot recorded before the first sandbox use leaves the flag set.
#[test]
fn s3_pre_sandbox_snapshot_restore_keeps_flag() {
    let mut host = MockHost::new(7);
    let mut mode = Mode::new(4).unwrap();
    mode.record_tick(&host);
    assert!(!mode.sandboxed());
    host.state.counter = 8;
    let out = mode.execute(&mut host, &rewind(0, false)).unwrap();
    assert_eq!(host.state.counter, 7);
    assert!(mode.sandboxed());
    assert!(out.sandboxed);
}

/// REQ-API-003 S3: the flag latches after a failing run_sba_and_triggers.
#[test]
fn s3_latches_on_sba_failure() {
    let mut host = MockHost::new(0);
    host.sba_error = Some(SandboxError::Unsupported("x".into()));
    let mut mode = Mode::new(4).unwrap();
    assert!(mode.execute(&mut host, &req(simple_cmd(), true)).is_err());
    assert!(mode.sandboxed());
}

/// REQ-API-003 S3: a Clone keeps the flag value it had, and the two are independent afterwards.
#[test]
fn s3_clone_keeps_flag() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(4).unwrap();
    let before = mode.clone();
    mode.execute(&mut host, &req(simple_cmd(), false)).unwrap();
    let after = mode.clone();
    assert!(!before.sandboxed());
    assert!(after.sandboxed());
    assert!(mode.sandboxed());
    // Using a clone of the unsandboxed mode does not touch the original.
    let mut fresh = Mode::new(4).unwrap();
    let mut copy = fresh.clone();
    copy.execute(&mut host, &req(simple_cmd(), false)).unwrap();
    assert!(copy.sandboxed());
    assert!(!fresh.sandboxed());
    fresh.record_tick(&host);
    assert!(!fresh.sandboxed());
}

/// REQ-API-003 S3 (property): over a fixed-seed pseudo-random mix of ticks, commands, failures
/// and rewinds the flag is true after the first execute and never falls; every Ok outcome says so.
#[test]
fn s3_property_flag_never_falls() {
    for seed in 1..=20u64 {
        let mut rng = Lcg(seed);
        let mut host = MockHost::new(0);
        let mut mode = Mode::new(1 + rng.below(5) as usize).unwrap();
        let mut used = false;
        for step in 0..200 {
            host.apply_error = (rng.below(3) == 0).then(|| SandboxError::Rejected("r".into()));
            host.sba_error = (rng.below(4) == 0).then(|| SandboxError::Unsupported("u".into()));
            if rng.below(3) == 0 {
                host.state.counter += 1;
                mode.record_tick(&host);
            }
            if !used {
                assert!(
                    !mode.sandboxed(),
                    "seed {seed} step {step}: flag set before use"
                );
            }
            let command = match rng.below(4) {
                0 => SandboxCommand::RewindToSnapshot {
                    ticks: rng.below(6) as usize,
                },
                1 => SandboxCommand::SetLibraryOrder {
                    player: pid(1),
                    order: vec![oid(rng.below(5))],
                },
                2 => simple_cmd(),
                _ => SandboxCommand::RevealTo {
                    object: oid(2),
                    viewers: vec![pid(2)],
                },
            };
            let r = mode.execute(&mut host, &req(command, rng.below(2) == 0));
            used = true;
            if let Ok(o) = r {
                assert!(o.sandboxed);
            }
            assert!(mode.sandboxed(), "seed {seed} step {step}: flag fell");
        }
    }
}

// ---------------------------------------------------------------- S5

/// REQ-API-003 S5: without the flag, run_sba_and_triggers is never called.
#[test]
fn s5_no_sba_when_not_requested() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(4).unwrap();
    let out = mode.execute(&mut host, &req(simple_cmd(), false)).unwrap();
    assert!(!out.ran_sba_and_triggers);
    assert_eq!(host.sba_runs(), 0);
}

/// REQ-API-003 S5: with the flag, run_sba_and_triggers is called exactly once, after apply.
#[test]
fn s5_sba_once_after_apply() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(4).unwrap();
    let out = mode.execute(&mut host, &req(simple_cmd(), true)).unwrap();
    assert!(out.ran_sba_and_triggers);
    assert_eq!(host.sba_runs(), 1);
    assert_eq!(host.applied().len(), 1);
    let a = host.index_of(|e| matches!(e, Ev::Apply(_))).unwrap();
    let s = host.index_of(|e| matches!(e, Ev::RunSba)).unwrap();
    assert!(a < s, "apply then run_sba");
}

/// REQ-API-003 S5: after an apply failure run_sba_and_triggers is never called.
#[test]
fn s5_no_sba_after_apply_failure() {
    let mut host = MockHost::new(0);
    host.apply_error = Some(SandboxError::Rejected("no".into()));
    let mut mode = Mode::new(4).unwrap();
    assert!(mode.execute(&mut host, &req(simple_cmd(), true)).is_err());
    assert_eq!(host.sba_runs(), 0);
}

/// REQ-API-003 S5: a successful rewind with the flag runs SBA once, after the restore.
#[test]
fn s5_rewind_runs_sba_after_restore() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(4).unwrap();
    three_ticks(&mut mode, &mut host);
    let out = mode.execute(&mut host, &rewind(1, true)).unwrap();
    assert!(out.ran_sba_and_triggers);
    assert_eq!(host.sba_runs(), 1);
    let r = host.index_of(|e| matches!(e, Ev::Restore(_))).unwrap();
    let s = host.index_of(|e| matches!(e, Ev::RunSba)).unwrap();
    assert!(r < s, "restore then run_sba");
    assert_eq!(host.state.counter, 2);
}

/// REQ-API-003 S5: a rewind without the flag does not run SBA.
#[test]
fn s5_rewind_without_flag_no_sba() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(4).unwrap();
    three_ticks(&mut mode, &mut host);
    let out = mode.execute(&mut host, &rewind(0, false)).unwrap();
    assert!(!out.ran_sba_and_triggers);
    assert_eq!(host.sba_runs(), 0);
}

// ---------------------------------------------------------------- S6

/// REQ-API-003 S6: the spawned id surfaces in the outcome; a rewind has none.
#[test]
fn s6_spawned_surfaces() {
    let mut host = MockHost::new(0);
    host.spawn = Some(oid(42));
    let mut mode = Mode::new(4).unwrap();
    let out = mode.execute(&mut host, &req(simple_cmd(), false)).unwrap();
    assert_eq!(out.spawned, Some(oid(42)));
    host.spawn = None;
    let out = mode.execute(&mut host, &req(simple_cmd(), true)).unwrap();
    assert_eq!(out.spawned, None);
}

/// REQ-API-003 S6: a rewind outcome has spawned None even if the host would spawn.
#[test]
fn s6_rewind_spawned_none() {
    let mut host = MockHost::new(0);
    host.spawn = Some(oid(42));
    let mut mode = Mode::new(4).unwrap();
    three_ticks(&mut mode, &mut host);
    let out = mode.execute(&mut host, &rewind(0, false)).unwrap();
    assert_eq!(out.spawned, None);
    assert!(out.sandboxed);
}

// ---------------------------------------------------------------- S7

/// REQ-API-003 S7: a failing apply is rolled back, the same error returned, the store unchanged.
#[test]
fn s7_apply_failure_rolls_back() {
    let mut host = MockHost::new(5);
    let mut mode = Mode::new(4).unwrap();
    mode.record_tick(&host);
    host.state.counter = 6;
    host.state.scratch = 11;
    let before = host.state.clone();
    host.apply_error = Some(SandboxError::Rejected("denied".into()));
    let err = mode
        .execute(&mut host, &req(simple_cmd(), true))
        .unwrap_err();
    assert_eq!(err, SandboxError::Rejected("denied".into()));
    assert_eq!(host.state, before);
    assert_eq!(mode.snapshots_held(), 1);
    mode.execute(&mut host, &rewind(0, false)).unwrap();
    assert_eq!(host.state, st(5, 0));
    assert_eq!(mode.snapshots_held(), 1);
}

/// REQ-API-003 S7: a failing run_sba_and_triggers after a good apply is rolled back too.
#[test]
fn s7_sba_failure_rolls_back() {
    let mut host = MockHost::new(5);
    let mut mode = Mode::new(4).unwrap();
    mode.record_tick(&host);
    host.state.counter = 6;
    let before = host.state.clone();
    host.sba_error = Some(SandboxError::Unsupported("sba".into()));
    let err = mode
        .execute(&mut host, &req(simple_cmd(), true))
        .unwrap_err();
    assert_eq!(err, SandboxError::Unsupported("sba".into()));
    assert_eq!(host.applied().len(), 1, "apply did run");
    assert_eq!(host.state, before);
    assert_eq!(mode.snapshots_held(), 1);
    host.sba_error = None;
    mode.execute(&mut host, &rewind(0, false)).unwrap();
    assert_eq!(host.state, st(5, 0));
}

/// REQ-API-003 S7: a rewind whose SBA follow-up fails restores the pre-call state and keeps
/// every snapshot it had.
#[test]
fn s7_rewind_sba_failure_rolls_back_and_keeps_snapshots() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(4).unwrap();
    three_ticks(&mut mode, &mut host);
    host.state.counter = 50;
    host.state.scratch = 4;
    let before = host.state.clone();
    host.sba_error = Some(SandboxError::Rejected("sba".into()));
    let err = mode.execute(&mut host, &rewind(1, true)).unwrap_err();
    assert_eq!(err, SandboxError::Rejected("sba".into()));
    assert_eq!(host.state, before);
    assert_eq!(mode.snapshots_held(), 3);
    host.sba_error = None;
    mode.execute(&mut host, &rewind(2, false)).unwrap();
    assert_eq!(host.state.counter, 1);
    assert_eq!(mode.snapshots_held(), 1);
}

// ---------------------------------------------------------------- S8

/// REQ-API-003 S8: rewind(0) restores the latest snapshot, repeatably.
#[test]
fn s8_rewind_zero_repeatable() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(8).unwrap();
    three_ticks(&mut mode, &mut host);
    host.state.counter = 9;
    mode.execute(&mut host, &rewind(0, false)).unwrap();
    assert_eq!(host.state.counter, 3);
    assert_eq!(mode.snapshots_held(), 3);
    host.state.counter = 10;
    mode.execute(&mut host, &rewind(0, false)).unwrap();
    assert_eq!(host.state.counter, 3);
}

/// REQ-API-003 S8: rewind(1) restores the second-newest, discards the newest, and repeats.
#[test]
fn s8_rewind_one() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(8).unwrap();
    three_ticks(&mut mode, &mut host);
    mode.execute(&mut host, &rewind(1, false)).unwrap();
    assert_eq!(host.state.counter, 2);
    assert_eq!(mode.snapshots_held(), 2);
    host.state.counter = 77;
    mode.execute(&mut host, &rewind(0, false)).unwrap();
    assert_eq!(host.state.counter, 2);
    assert_eq!(mode.snapshots_held(), 2);
}

/// REQ-API-003 S8: rewind(2) from three snapshots restores the first and leaves one.
#[test]
fn s8_rewind_two() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(8).unwrap();
    three_ticks(&mut mode, &mut host);
    mode.execute(&mut host, &rewind(2, false)).unwrap();
    assert_eq!(host.state.counter, 1);
    assert_eq!(mode.snapshots_held(), 1);
}

/// REQ-API-003 S8: ticks >= held is NotEnoughSnapshots with exact numbers, nothing changed.
#[test]
fn s8_not_enough_snapshots() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(8).unwrap();
    three_ticks(&mut mode, &mut host);
    host.state.counter = 123;
    host.state.scratch = 5;
    let before = host.state.clone();
    let err = mode.execute(&mut host, &rewind(3, true)).unwrap_err();
    assert_eq!(
        err,
        SandboxError::Snapshot(SnapshotError::NotEnoughSnapshots {
            requested: 3,
            available: 3
        })
    );
    assert_eq!(host.state, before);
    assert_eq!(mode.snapshots_held(), 3);
    assert_eq!(host.sba_runs(), 0);
    // Store unchanged: all three still reachable.
    mode.execute(&mut host, &rewind(2, false)).unwrap();
    assert_eq!(host.state.counter, 1);
}

/// REQ-API-003 S8: any rewind on an empty store is NotEnoughSnapshots with available 0.
#[test]
fn s8_empty_store() {
    for ticks in [0usize, 1, 7] {
        let mut host = MockHost::new(4);
        let mut mode = Mode::new(8).unwrap();
        let err = mode.execute(&mut host, &rewind(ticks, false)).unwrap_err();
        assert_eq!(
            err,
            SandboxError::Snapshot(SnapshotError::NotEnoughSnapshots {
                requested: ticks,
                available: 0
            })
        );
        assert_eq!(host.state, st(4, 0));
        assert_eq!(mode.snapshots_held(), 0);
    }
}

/// REQ-API-003 S8, R12: usize::MAX ticks never panics, on empty and non-empty stores.
#[test]
fn s8_usize_max_ticks() {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(8).unwrap();
    let err = mode
        .execute(&mut host, &rewind(usize::MAX, true))
        .unwrap_err();
    assert_eq!(
        err,
        SandboxError::Snapshot(SnapshotError::NotEnoughSnapshots {
            requested: usize::MAX,
            available: 0
        })
    );
    three_ticks(&mut mode, &mut host);
    let err = mode
        .execute(&mut host, &rewind(usize::MAX, false))
        .unwrap_err();
    assert_eq!(
        err,
        SandboxError::Snapshot(SnapshotError::NotEnoughSnapshots {
            requested: usize::MAX,
            available: 3
        })
    );
    assert_eq!(mode.snapshots_held(), 3);
}

// ---------------------------------------------------------------- S9

/// REQ-API-003 S9: Display is non-empty for every variant, and SandboxError is an Error.
#[test]
fn s9_display_and_error_trait() {
    fn is_error<E: std::error::Error>(_: &E) {}
    let errs = [
        SandboxError::Snapshot(SnapshotError::ZeroCapacity),
        SandboxError::Snapshot(SnapshotError::NotEnoughSnapshots {
            requested: 2,
            available: 1,
        }),
        SandboxError::Rejected("why".into()),
        SandboxError::Rejected(String::new()),
        SandboxError::Unsupported("what".into()),
        SandboxError::Unsupported(String::new()),
    ];
    for e in &errs {
        is_error(e);
        assert!(!e.to_string().is_empty(), "{e:?}");
        let _boxed: Box<dyn std::error::Error> = Box::new(e.clone());
    }
}

/// REQ-API-003 S9: Rejected and Unsupported pass through execute unchanged, from apply and from
/// run_sba_and_triggers.
#[test]
fn s9_rejected_unsupported_pass_through() {
    for e in [
        SandboxError::Rejected("r".into()),
        SandboxError::Unsupported("u".into()),
    ] {
        let mut host = MockHost::new(0);
        host.apply_error = Some(e.clone());
        let mut mode = Mode::new(2).unwrap();
        assert_eq!(
            mode.execute(&mut host, &req(simple_cmd(), false)),
            Err(e.clone())
        );

        let mut host = MockHost::new(0);
        host.sba_error = Some(e.clone());
        assert_eq!(mode.execute(&mut host, &req(simple_cmd(), true)), Err(e));
    }
}

// ---------------------------------------------------------------- S10

type Run = (
    Vec<Result<SandboxOutcome, SandboxError>>,
    MockState,
    Vec<Ev>,
    usize,
);

fn scripted() -> Run {
    let mut host = MockHost::new(0);
    let mut mode = Mode::new(3).unwrap();
    let mut outs = Vec::new();
    let mut rng = Lcg(2024);
    for i in 0..60 {
        host.apply_error = (i % 7 == 3).then(|| SandboxError::Rejected("r".into()));
        host.sba_error = (i % 11 == 5).then(|| SandboxError::Unsupported("u".into()));
        host.spawn = (i % 5 == 0).then(|| oid(i as u64));
        if rng.below(2) == 0 {
            host.state.counter += 1;
            mode.record_tick(&host);
        }
        let command = if rng.below(3) == 0 {
            SandboxCommand::RewindToSnapshot {
                ticks: rng.below(4) as usize,
            }
        } else {
            simple_cmd()
        };
        outs.push(mode.execute(&mut host, &req(command, rng.below(2) == 0)));
    }
    (
        outs,
        host.state.clone(),
        host.log.clone(),
        mode.snapshots_held(),
    )
}

/// REQ-API-003 S10 (R3): the same script twice gives equal outcomes, final state and call log.
#[test]
fn s10_deterministic() {
    let a = scripted();
    let b = scripted();
    assert_eq!(a, b);
    assert!(a.0.iter().any(Result::is_ok));
    assert!(a.0.iter().any(Result::is_err));
}
