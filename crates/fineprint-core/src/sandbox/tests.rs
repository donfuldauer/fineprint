// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-003 (and REQ-CORE-005 for the snapshot store): executor semantics E1-E7 of
//! [`SandboxMode::execute`] against a recording mock host.

use std::cell::{Cell, RefCell};

use fineprint_base::ids::{ObjectId, PlayerId};

use super::*;

/// One call the mock host saw.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Restore(i64),
    Apply,
    Sba,
}

/// A host whose whole state is one integer. `apply` adds 1 (before failing, when told to
/// fail) and the settle adds 100, so a missed restore is visible.
#[derive(Default)]
struct Mock {
    value: i64,
    snapshots: Cell<usize>,
    calls: RefCell<Vec<Call>>,
    apply_error: Option<SandboxError>,
    sba_error: Option<SandboxError>,
    spawned: Option<ObjectId>,
}

impl Mock {
    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

impl SandboxHost for Mock {
    type Snapshot = i64;

    fn snapshot(&self) -> i64 {
        self.snapshots.set(self.snapshots.get() + 1);
        self.value
    }

    fn restore(&mut self, snapshot: i64) {
        self.calls.borrow_mut().push(Call::Restore(snapshot));
        self.value = snapshot;
    }

    fn apply(&mut self, _command: &SandboxCommand) -> Result<SandboxApplied, SandboxError> {
        self.calls.borrow_mut().push(Call::Apply);
        self.value += 1;
        match &self.apply_error {
            Some(e) => Err(e.clone()),
            None => Ok(SandboxApplied {
                spawned: self.spawned,
            }),
        }
    }

    fn run_sba_and_triggers(&mut self) -> Result<(), SandboxError> {
        self.calls.borrow_mut().push(Call::Sba);
        self.value += 100;
        match &self.sba_error {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }
}

fn life_request(run_after: bool) -> SandboxRequest {
    SandboxRequest {
        command: SandboxCommand::MutatePlayer {
            player: PlayerId::new(1),
            mutations: vec![PlayerMutation::SetLife(7)],
        },
        run_sba_and_triggers_after: run_after,
    }
}

fn rewind_request(ticks: usize, run_after: bool) -> SandboxRequest {
    SandboxRequest {
        command: SandboxCommand::RewindToSnapshot { ticks },
        run_sba_and_triggers_after: run_after,
    }
}

/// A mode holding the ticks 10, 20, 30 (30 is the latest).
fn mode_with_ticks() -> SandboxMode<i64> {
    let mut mode = SandboxMode::new(8).expect("capacity");
    let mut host = Mock::default();
    for v in [10, 20, 30] {
        host.value = v;
        mode.record_tick(&host);
    }
    mode
}

/// REQ-API-003: construction; the flag starts false; capacity 0 is the store's error.
#[test]
fn req_api_003_new_and_default_capacity() {
    assert_eq!(
        SandboxMode::<i64>::new(0).err(),
        Some(SandboxError::Snapshot(SnapshotError::ZeroCapacity))
    );
    let mut mode = SandboxMode::<i64>::with_default_capacity();
    assert!(!mode.sandboxed());
    assert_eq!(mode.snapshots_held(), 0);
    assert_eq!(DEFAULT_SNAPSHOT_CAPACITY, 64);
    let mut host = Mock::default();
    for v in 0..100 {
        host.value = v;
        mode.record_tick(&host);
    }
    assert_eq!(mode.snapshots_held(), DEFAULT_SNAPSHOT_CAPACITY);
    assert!(!mode.sandboxed());
}

/// REQ-API-003 (E1), REQ-CORE-005: recording ticks never raises the flag.
#[test]
fn req_api_003_record_tick_does_not_set_flag() {
    let mut mode = SandboxMode::<i64>::new(2).expect("capacity");
    let host = Mock::default();
    mode.record_tick(&host);
    mode.record_tick(&host);
    mode.record_tick(&host);
    assert_eq!(mode.snapshots_held(), 2);
    assert!(!mode.sandboxed());
    assert_eq!(host.snapshots.get(), 3);
}

/// REQ-API-003 (E1, E4, E5, E6): a successful command without the settle.
#[test]
fn req_api_003_success_without_settle() {
    let mut mode = SandboxMode::<i64>::new(4).expect("capacity");
    let mut host = Mock {
        spawned: Some(ObjectId::new(9)),
        ..Mock::default()
    };
    let out = mode.execute(&mut host, &life_request(false)).expect("ok");
    assert_eq!(
        out,
        SandboxOutcome {
            sandboxed: true,
            ran_sba_and_triggers: false,
            spawned: Some(ObjectId::new(9)),
        }
    );
    assert!(mode.sandboxed());
    assert_eq!(host.calls(), vec![Call::Apply]);
    assert_eq!(host.value, 1);
    assert_eq!(mode.snapshots_held(), 0);
}

/// REQ-API-003 (E4, E5): the settle runs exactly once, after apply.
#[test]
fn req_api_003_success_with_settle_after_apply() {
    let mut mode = SandboxMode::<i64>::new(4).expect("capacity");
    let mut host = Mock::default();
    let out = mode.execute(&mut host, &life_request(true)).expect("ok");
    assert!(out.sandboxed);
    assert!(out.ran_sba_and_triggers);
    assert_eq!(out.spawned, None);
    assert_eq!(host.calls(), vec![Call::Apply, Call::Sba]);
    assert_eq!(host.value, 101);
}

/// REQ-API-003 (E1, E2, E5): an apply error restores the host, leaves the store alone, never
/// runs the settle, and still latches the flag.
#[test]
fn req_api_003_apply_error_is_all_or_nothing() {
    let mut mode = mode_with_ticks();
    let mut host = Mock {
        value: 5,
        apply_error: Some(SandboxError::Rejected("no".to_owned())),
        ..Mock::default()
    };
    let err = mode.execute(&mut host, &life_request(true)).unwrap_err();
    assert_eq!(err, SandboxError::Rejected("no".to_owned()));
    assert!(mode.sandboxed());
    assert_eq!(host.value, 5);
    assert_eq!(host.calls(), vec![Call::Apply, Call::Restore(5)]);
    assert_eq!(mode.snapshots_held(), 3);
    // The store is untouched: rewinding 0 still gives the latest tick.
    let mut probe = Mock::default();
    mode.execute(&mut probe, &rewind_request(0, false))
        .expect("rewind");
    assert_eq!(probe.value, 30);
}

/// REQ-API-003 (E2, E5): a settle error restores the state from before the apply.
#[test]
fn req_api_003_settle_error_restores() {
    let mut mode = SandboxMode::<i64>::new(4).expect("capacity");
    let mut host = Mock {
        value: 3,
        sba_error: Some(SandboxError::Unsupported("settle".to_owned())),
        ..Mock::default()
    };
    let err = mode.execute(&mut host, &life_request(true)).unwrap_err();
    assert_eq!(err, SandboxError::Unsupported("settle".to_owned()));
    assert_eq!(host.value, 3);
    assert_eq!(host.calls(), vec![Call::Apply, Call::Sba, Call::Restore(3)]);
    assert!(mode.sandboxed());
}

/// REQ-API-003 (E3, E6), REQ-CORE-005: a rewind restores the snapshot `ticks` before the
/// latest, discards the newer ones and never calls apply.
#[test]
fn req_api_003_rewind_uses_snapshot_store() {
    let mut mode = mode_with_ticks();
    let mut host = Mock {
        value: 99,
        spawned: Some(ObjectId::new(4)),
        ..Mock::default()
    };
    let out = mode
        .execute(&mut host, &rewind_request(1, false))
        .expect("ok");
    assert_eq!(out.spawned, None);
    assert!(!out.ran_sba_and_triggers);
    assert!(out.sandboxed);
    assert_eq!(host.value, 20);
    assert_eq!(host.calls(), vec![Call::Restore(20)]);
    assert_eq!(mode.snapshots_held(), 2);
    // The store's latest is now the restored tick.
    let mut probe = Mock::default();
    mode.execute(&mut probe, &rewind_request(0, false))
        .expect("rewind");
    assert_eq!(probe.value, 20);
    assert_eq!(mode.snapshots_held(), 2);
}

/// REQ-API-003 (E3): `ticks = 0` restores the latest tick and keeps every snapshot.
#[test]
fn req_api_003_rewind_zero_restores_latest() {
    let mut mode = mode_with_ticks();
    let mut host = Mock {
        value: 1,
        ..Mock::default()
    };
    mode.execute(&mut host, &rewind_request(0, false))
        .expect("ok");
    assert_eq!(host.value, 30);
    assert_eq!(mode.snapshots_held(), 3);
}

/// REQ-API-003 (E1, E3): a rewind past the store is a snapshot error; host and store unchanged;
/// the flag latches anyway.
#[test]
fn req_api_003_rewind_error() {
    let mut mode = mode_with_ticks();
    let mut host = Mock {
        value: 42,
        ..Mock::default()
    };
    let err = mode
        .execute(&mut host, &rewind_request(3, true))
        .unwrap_err();
    assert_eq!(
        err,
        SandboxError::Snapshot(SnapshotError::NotEnoughSnapshots {
            requested: 3,
            available: 3,
        })
    );
    assert_eq!(host.value, 42);
    assert!(host.calls().is_empty());
    assert_eq!(mode.snapshots_held(), 3);
    assert!(mode.sandboxed());
    // An empty store: any rewind fails.
    let mut empty = SandboxMode::<i64>::new(1).expect("capacity");
    assert!(matches!(
        empty.execute(&mut host, &rewind_request(0, false)),
        Err(SandboxError::Snapshot(
            SnapshotError::NotEnoughSnapshots { .. }
        ))
    ));
    assert!(empty.sandboxed());
}

/// REQ-API-003 (E2, E3, E5): a rewind followed by a failing settle restores the pre-call state
/// and does not commit the rewound store.
#[test]
fn req_api_003_rewind_then_settle_error() {
    let mut mode = mode_with_ticks();
    let mut host = Mock {
        value: 77,
        sba_error: Some(SandboxError::Rejected("settle".to_owned())),
        ..Mock::default()
    };
    let err = mode
        .execute(&mut host, &rewind_request(2, true))
        .unwrap_err();
    assert_eq!(err, SandboxError::Rejected("settle".to_owned()));
    assert_eq!(host.value, 77);
    assert_eq!(
        host.calls(),
        vec![Call::Restore(10), Call::Sba, Call::Restore(77)]
    );
    assert_eq!(mode.snapshots_held(), 3);
}

/// REQ-API-003 (E3, E5): the settle runs once after a successful rewind.
#[test]
fn req_api_003_rewind_with_settle() {
    let mut mode = mode_with_ticks();
    let mut host = Mock::default();
    let out = mode
        .execute(&mut host, &rewind_request(2, true))
        .expect("ok");
    assert!(out.ran_sba_and_triggers);
    assert_eq!(host.calls(), vec![Call::Restore(10), Call::Sba]);
    assert_eq!(host.value, 110);
    assert_eq!(mode.snapshots_held(), 1);
}

/// REQ-API-003: the flag can never be cleared: restoring a snapshot taken before the first
/// sandbox use leaves it set, and `Clone` copies it.
#[test]
fn req_api_003_flag_survives_rewind_to_pre_sandbox_tick() {
    let mut mode = SandboxMode::<i64>::new(4).expect("capacity");
    let mut host = Mock::default();
    mode.record_tick(&host);
    let pristine = mode.clone();
    assert!(!pristine.sandboxed());
    mode.execute(&mut host, &life_request(false)).expect("ok");
    mode.execute(&mut host, &rewind_request(0, false))
        .expect("rewind");
    assert_eq!(host.value, 0);
    assert!(mode.sandboxed());
    let copy = mode.clone();
    assert!(copy.sandboxed());
    assert!(!pristine.sandboxed());
}

/// REQ-API-003 (E7): the same inputs give the same outputs.
#[test]
fn req_api_003_deterministic() {
    let run = || {
        let mut mode = mode_with_ticks();
        let mut host = Mock::default();
        let a = mode.execute(&mut host, &life_request(true));
        let b = mode.execute(&mut host, &rewind_request(1, false));
        let c = mode.execute(&mut host, &rewind_request(5, false));
        (a, b, c, host.value, host.calls(), mode.snapshots_held())
    };
    assert_eq!(run(), run());
}

/// REQ-API-003: error display and conversion.
#[test]
fn req_api_003_error_display() {
    let snap = SandboxError::from(SnapshotError::ZeroCapacity);
    assert_eq!(snap, SandboxError::Snapshot(SnapshotError::ZeroCapacity));
    assert!(snap.to_string().starts_with("sandbox snapshot error"));
    assert!(
        SandboxError::Rejected("x".to_owned())
            .to_string()
            .contains("rejected: x")
    );
    assert!(
        SandboxError::Unsupported("y".to_owned())
            .to_string()
            .contains("unsupported: y")
    );
    let boxed: Box<dyn std::error::Error> = Box::new(snap);
    assert!(!boxed.to_string().is_empty());
}
