// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared mock host for the `fineprint_core::sandbox` spec tests (REQ-API-003). Black-box: built
//! from the public API only.

#![allow(dead_code)]

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::sandbox::{SandboxApplied, SandboxCommand, SandboxError, SandboxHost};
use fineprint_core::zones::{Position, ZoneId};

pub fn pid(n: u64) -> PlayerId {
    PlayerId::new(n)
}

pub fn oid(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// One call the executor made to the host.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Restore(MockState),
    Apply(SandboxCommand),
    RunSba,
}

/// The whole mock game state: this is also the snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockState {
    /// Bumped by the tests between ticks.
    pub counter: i64,
    /// Partially mutated by `apply` before it fails.
    pub scratch: i64,
}

/// A host whose snapshot is its entire game state; the call log lives outside the state.
#[derive(Clone, Debug)]
pub struct MockHost {
    pub state: MockState,
    pub log: Vec<Ev>,
    pub apply_error: Option<SandboxError>,
    pub sba_error: Option<SandboxError>,
    pub spawn: Option<ObjectId>,
    /// Number of `snapshot()` calls (interior, since `snapshot` takes `&self`).
    pub snaps: std::cell::Cell<usize>,
}

impl MockHost {
    pub fn new(counter: i64) -> Self {
        MockHost {
            state: MockState {
                counter,
                scratch: 0,
            },
            log: Vec::new(),
            apply_error: None,
            sba_error: None,
            spawn: None,
            snaps: std::cell::Cell::new(0),
        }
    }

    pub fn count(&self, pred: impl Fn(&Ev) -> bool) -> usize {
        self.log.iter().filter(|e| pred(e)).count()
    }

    pub fn applied(&self) -> Vec<SandboxCommand> {
        self.log
            .iter()
            .filter_map(|e| match e {
                Ev::Apply(c) => Some(c.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn snapshots_taken(&self) -> usize {
        self.snaps.get()
    }

    pub fn sba_runs(&self) -> usize {
        self.count(|e| matches!(e, Ev::RunSba))
    }

    pub fn index_of(&self, pred: impl Fn(&Ev) -> bool) -> Option<usize> {
        self.log.iter().position(pred)
    }
}

impl SandboxHost for MockHost {
    type Snapshot = MockState;

    fn snapshot(&self) -> MockState {
        self.snaps.set(self.snaps.get() + 1);
        self.state.clone()
    }

    fn restore(&mut self, snapshot: MockState) {
        self.log.push(Ev::Restore(snapshot.clone()));
        self.state = snapshot;
    }

    fn apply(&mut self, command: &SandboxCommand) -> Result<SandboxApplied, SandboxError> {
        self.log.push(Ev::Apply(command.clone()));
        // A partial mutation first, so a failure leaves the state dirty.
        self.state.scratch += 100;
        self.state.counter += 1;
        if let Some(e) = self.apply_error.clone() {
            return Err(e);
        }
        Ok(SandboxApplied {
            spawned: self.spawn,
        })
    }

    fn run_sba_and_triggers(&mut self) -> Result<(), SandboxError> {
        self.log.push(Ev::RunSba);
        self.state.scratch += 1000;
        match self.sba_error.clone() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// A simple command to execute.
pub fn simple_cmd() -> SandboxCommand {
    SandboxCommand::MoveObject {
        object: oid(1),
        to: ZoneId::Battlefield,
        position: Position::Top,
        bypass_replacements: false,
        bypass_triggers: false,
    }
}

/// A fixed-seed LCG (Numerical Recipes constants), the only randomness in these tests.
pub struct Lcg(pub u64);

impl Lcg {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}
