// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Sandbox commands: developer and puzzle controls, the always-on `sandboxed` flag and snapshot
//! rewind (REQ-API-003, SRS 13.3).
//!
//! **Commands.** [`SandboxCommand`] is the typed command set of SRS 13.3, all eight groups:
//! `SpawnCard`, `MoveObject` (optionally bypassing replacement effects and triggers),
//! `MutatePlayer` ([`PlayerMutation`]), `MutatePermanent` ([`PermanentMutation`]),
//! `JumpToPhaseStep` (optionally clearing the stack and combat), the three `Inject*` commands
//! (ad hoc DSL nodes), `RewindToSnapshot` and `SetLibraryOrder` / `RevealTo`. A
//! [`SandboxRequest`] pairs a command with `run_sba_and_triggers_after`.
//!
//! **Executor.** [`SandboxMode`] is the per-match sandbox state: the sticky `sandboxed` flag and
//! a [`SnapshotStore`] of decision-tick snapshots (REQ-CORE-005). [`SandboxMode::execute`]
//! raises the flag before anything else (even for a call that then fails), makes every command
//! all-or-nothing by restoring a snapshot taken at entry, rewinds through the snapshot store for
//! `RewindToSnapshot`, and runs one SBA-and-trigger settle afterwards when asked. Nothing lowers
//! the flag: it lives outside every snapshot, there is no setter, and restoring any snapshot
//! (also one recorded before the first sandbox use) leaves it set.
//!
//! **Host seam.** The executor works on any [`SandboxHost`]: a component set that can snapshot,
//! restore, apply one command and settle. [`StateSandboxHost`] is the reference host over the
//! engine's public components (game state, zones, permanents, memory, events, knowledge, mana
//! pools). The facade records every decision tick and exposes the sticky flag through
//! [`SandboxMode::sandboxed`].
//!
//! **Not CR procedures.** Sandbox commands are engine-level tooling outside the rules (SRS 2.5:
//! engine-level undo is not governed by the game's own rules); nothing here implements or cites
//! a rule. **Determinism** (R3): no clock, no randomness, no hash-ordered iteration; the same
//! inputs give the same outputs.

mod host;

#[cfg(test)]
mod host_tests;
#[cfg(test)]
mod tests;

use std::fmt;

use fineprint_base::ids::{ObjectId, PlayerId};

use crate::events::{Phase, Step};
use crate::memory::ChoiceValue;
use crate::permanent::AttachTarget;
use crate::state::DesignationValue;
use crate::txn::{SnapshotError, SnapshotStore};
use crate::zones::{Position, ZoneId};

pub use host::StateSandboxHost;
pub use host::{InjectedKind, InjectedNode, SandboxComponents, SandboxHook, SandboxHostSnapshot};

/// One sandbox call: a command plus whether to run SBAs and trigger placement afterwards
/// (REQ-API-003, SRS 13.3 `runSbaAndTriggersAfter`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SandboxRequest {
    /// The command.
    pub command: SandboxCommand,
    /// Whether one SBA-and-trigger-placement settle runs after the command succeeded.
    pub run_sba_and_triggers_after: bool,
}

/// Whether more than `levels` arrays and objects are open at some place in `value`. Doesn't
/// recurse: the value can be one that a caller built itself.
fn deeper_than(value: &serde_json::Value, levels: usize) -> bool {
    use serde_json::Value;
    let mut open = vec![(value, 1)];
    while let Some((value, level)) = open.pop() {
        match value {
            Value::Array(_) | Value::Object(_) if level > levels => return true,
            Value::Array(items) => open.extend(items.iter().map(|v| (v, level + 1))),
            Value::Object(map) => open.extend(map.values().map(|v| (v, level + 1))),
            _ => {}
        }
    }
    false
}

impl SandboxCommand {
    /// R12. Refuses an injected node that is nested deeper than a definition can be
    /// ([`MAX_DEPTH`](fineprint_dsl::canonical::MAX_DEPTH)). Whatever clones, writes or decodes a
    /// node recurses over its levels, so this comes first.
    pub(crate) fn check_nesting(&self) -> Result<(), SandboxError> {
        use fineprint_dsl::canonical::MAX_DEPTH;
        match self {
            SandboxCommand::InjectContinuousEffect { node, .. }
            | SandboxCommand::InjectReplacementEffect { node, .. }
            | SandboxCommand::InjectTrigger { node, .. }
                if deeper_than(node, MAX_DEPTH) =>
            {
                Err(SandboxError::Rejected(format!(
                    "nesting depth of the node exceeds {MAX_DEPTH}"
                )))
            }
            _ => Ok(()),
        }
    }
}

/// A sandbox command (REQ-API-003, SRS 13.3): the eight command groups.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all_fields = "camelCase")]
pub enum SandboxCommand {
    /// Group 1: create a card of any definition in any zone and position, under a given owner
    /// and controller, face up or face down.
    SpawnCard {
        /// The card definition id.
        card_def_id: String,
        /// The destination zone.
        zone: ZoneId,
        /// The position in an ordered destination.
        position: Position,
        /// The owner.
        owner: PlayerId,
        /// The controller (meaningful on the battlefield and the stack only).
        controller: PlayerId,
        /// Whether the new object is face down.
        face_down: bool,
    },
    /// Group 2: move an object, optionally bypassing replacement effects and triggers.
    MoveObject {
        /// The object.
        object: ObjectId,
        /// The destination zone.
        to: ZoneId,
        /// The position in an ordered destination.
        position: Position,
        /// Skip replacement effects for this move.
        bypass_replacements: bool,
        /// Keep the move invisible to trigger detection.
        bypass_triggers: bool,
    },
    /// Group 3: change a player's state.
    MutatePlayer {
        /// The player.
        player: PlayerId,
        /// The mutations, applied in order.
        mutations: Vec<PlayerMutation>,
    },
    /// Group 4: change a permanent's state.
    MutatePermanent {
        /// The permanent.
        object: ObjectId,
        /// The mutations, applied in order.
        mutations: Vec<PermanentMutation>,
    },
    /// Group 5: jump to a phase (and step), optionally clearing the stack and combat.
    JumpToPhaseStep {
        /// The phase.
        phase: Phase,
        /// The step, which must belong to `phase`; `None` for a phase without a step.
        step: Option<Step>,
        /// Remove every object from the stack.
        clear_stack: bool,
        /// Clear every permanent's combat state.
        clear_combat: bool,
    },
    /// Group 6: inject an ad hoc continuous-effect DSL node.
    InjectContinuousEffect {
        /// The DSL node (untrusted JSON).
        node: serde_json::Value,
        /// Its controller.
        controller: PlayerId,
        /// Its source object, if any.
        source: Option<ObjectId>,
    },
    /// Group 6: inject an ad hoc replacement-effect DSL node.
    InjectReplacementEffect {
        /// The DSL node (untrusted JSON).
        node: serde_json::Value,
        /// Its controller.
        controller: PlayerId,
        /// Its source object, if any.
        source: Option<ObjectId>,
    },
    /// Group 6: inject an ad hoc triggered-ability DSL node.
    InjectTrigger {
        /// The DSL node (untrusted JSON).
        node: serde_json::Value,
        /// Its controller.
        controller: PlayerId,
        /// Its source object, if any.
        source: Option<ObjectId>,
    },
    /// Group 7: undo `ticks` decision ticks through the snapshot store (`0` restores the latest
    /// recorded tick). Handled by [`SandboxMode::execute`], never by a host.
    RewindToSnapshot {
        /// How many recorded ticks before the latest to go back.
        ticks: usize,
    },
    /// Group 8: set the order of a player's library explicitly.
    SetLibraryOrder {
        /// The library's owner.
        player: PlayerId,
        /// The new order, top of library first; exactly the library's current contents.
        order: Vec<ObjectId>,
    },
    /// Group 8: make the listed players know the object's identity.
    RevealTo {
        /// The object.
        object: ObjectId,
        /// The players who learn its identity.
        viewers: Vec<PlayerId>,
    },
}

impl crate::rename::Rename for SandboxCommand {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        match self {
            Self::MoveObject { object, .. } | Self::RevealTo { object, .. } => object.rename(to),
            Self::MutatePermanent { object, mutations } => {
                object.rename(to);
                for mutation in mutations {
                    if let PermanentMutation::Attach(host) = mutation {
                        host.rename(to);
                    }
                }
            }
            Self::MutatePlayer { mutations, .. } => {
                for mutation in mutations {
                    if let PlayerMutation::SetManaPool(units) = mutation {
                        units.rename(to);
                    }
                }
            }
            Self::InjectContinuousEffect { source, .. }
            | Self::InjectReplacementEffect { source, .. }
            | Self::InjectTrigger { source, .. } => source.rename(to),
            Self::SetLibraryOrder { order, .. } => order.rename(to),
            Self::SpawnCard { .. }
            | Self::JumpToPhaseStep { .. }
            | Self::RewindToSnapshot { .. } => {}
        }
    }
}

/// One change to a player (REQ-API-003, SRS 13.3 `MutatePlayer`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all_fields = "camelCase")]
pub enum PlayerMutation {
    /// Set the life total.
    SetLife(i64),
    /// Set the number of player counters of `kind`; 0 removes the counter.
    SetCounter {
        /// The counter kind (an open string).
        kind: String,
        /// The new amount (not negative).
        amount: i64,
    },
    /// Replace the mana pool; restricted mana is allowed.
    SetManaPool(Vec<crate::mana::ManaUnit>),
    /// Set a designation (monarch, initiative, speed, city's blessing, Ring level, day/night:
    /// open string keys).
    SetDesignation {
        /// The designation key.
        key: String,
        /// Its value.
        value: DesignationValue,
    },
    /// Remove a designation.
    ClearDesignation {
        /// The designation key.
        key: String,
    },
    /// Set the number of lands played this turn.
    SetLandsPlayedThisTurn(u32),
}

/// One change to a permanent (REQ-API-003, SRS 13.3 `MutatePermanent`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all_fields = "camelCase")]
pub enum PermanentMutation {
    /// Tapped or untapped.
    SetTapped(bool),
    /// Flipped or unflipped.
    SetFlipped(bool),
    /// Face down or face up.
    SetFaceDown(bool),
    /// Phased out or phased in.
    SetPhasedOut(bool),
    /// Set the number of counters of `kind`; 0 removes them.
    SetCounter {
        /// The counter kind (an open string).
        kind: String,
        /// The new amount (not negative).
        amount: i64,
    },
    /// Set the marked damage (not negative).
    SetDamage(i64),
    /// Set a designation.
    SetDesignation {
        /// The designation key.
        key: String,
        /// Its value.
        value: DesignationValue,
    },
    /// Remove a designation.
    ClearDesignation {
        /// The designation key.
        key: String,
    },
    /// Attach the permanent to a permanent or player.
    Attach(AttachTarget),
    /// Unattach the permanent.
    Detach,
    /// Give control to a player.
    SetController(PlayerId),
    /// Transformed or converted (back face up) or not.
    SetTransformed(bool),
    /// Meld with a partner permanent.
    Meld {
        /// The partner.
        partner: ObjectId,
    },
    /// Merge onto another permanent, over or under it.
    Merge {
        /// The permanent merged with.
        onto: ObjectId,
        /// Whether this permanent goes under it.
        under: bool,
    },
    /// Set a Memory choice field.
    SetMemoryChoice {
        /// The choice key.
        key: String,
        /// The chosen value.
        value: ChoiceValue,
    },
}

/// What [`SandboxHost::apply`] reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SandboxApplied {
    /// The object a `SpawnCard` created.
    pub spawned: Option<ObjectId>,
}

/// What [`SandboxMode::execute`] reports on success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxOutcome {
    /// Always `true`: the match has used a sandbox command.
    pub sandboxed: bool,
    /// Whether the SBA-and-trigger settle ran after the command.
    pub ran_sba_and_triggers: bool,
    /// The object a `SpawnCard` created (`None` for every other command).
    pub spawned: Option<ObjectId>,
}

/// Why a sandbox command failed (REQ-API-003). A failed command changes nothing but the
/// `sandboxed` flag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SandboxError {
    /// `RewindToSnapshot` could not rewind (also `ZeroCapacity` from [`SandboxMode::new`]).
    Snapshot(SnapshotError),
    /// The host refused the command (unknown object or player, illegal argument, ...).
    Rejected(String),
    /// The component set has no representation for the command.
    Unsupported(String),
}

impl fmt::Display for SandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SandboxError::Snapshot(e) => write!(f, "sandbox snapshot error: {e}"),
            SandboxError::Rejected(why) => write!(f, "sandbox command rejected: {why}"),
            SandboxError::Unsupported(what) => write!(f, "sandbox command unsupported: {what}"),
        }
    }
}

impl std::error::Error for SandboxError {}

impl From<SnapshotError> for SandboxError {
    fn from(e: SnapshotError) -> SandboxError {
        SandboxError::Snapshot(e)
    }
}

/// The component set a [`SandboxMode`] drives (REQ-API-003).
pub trait SandboxHost {
    /// Everything a rewind must restore.
    type Snapshot: Clone;

    /// A snapshot of everything a rewind must restore.
    fn snapshot(&self) -> Self::Snapshot;

    /// Restores a snapshot taken by [`SandboxHost::snapshot`].
    fn restore(&mut self, snapshot: Self::Snapshot);

    /// Applies one command. Never called with `RewindToSnapshot` (the executor handles it).
    ///
    /// # Errors
    /// [`SandboxError::Rejected`] or [`SandboxError::Unsupported`].
    fn apply(&mut self, command: &SandboxCommand) -> Result<SandboxApplied, SandboxError>;

    /// One SBA-and-trigger-placement settle.
    ///
    /// # Errors
    /// Any [`SandboxError`] the settle reports.
    fn run_sba_and_triggers(&mut self) -> Result<(), SandboxError>;
}

/// The default number of decision-tick snapshots a [`SandboxMode`] keeps.
pub const DEFAULT_SNAPSHOT_CAPACITY: usize = 64;

/// The per-match sandbox state (REQ-API-003): the sticky `sandboxed` flag and the snapshot store
/// of decision ticks (REQ-CORE-005). It lives OUTSIDE every snapshot, so restoring a snapshot
/// never touches the flag. Nothing lowers the flag; `Clone` copies it as is.
#[derive(Clone, Debug)]
pub struct SandboxMode<S: Clone> {
    sandboxed: bool,
    store: SnapshotStore<S>,
}

impl<S: Clone> SandboxMode<S> {
    /// A sandbox state that keeps at most `snapshot_capacity` decision ticks; the flag is
    /// `false`.
    ///
    /// # Errors
    /// `SandboxError::Snapshot(SnapshotError::ZeroCapacity)` if `snapshot_capacity` is 0.
    pub fn new(snapshot_capacity: usize) -> Result<Self, SandboxError> {
        Ok(SandboxMode {
            sandboxed: false,
            store: SnapshotStore::new(snapshot_capacity)?,
        })
    }

    /// A sandbox state with [`DEFAULT_SNAPSHOT_CAPACITY`]; the flag is `false`.
    #[must_use]
    pub fn with_default_capacity() -> Self {
        match SandboxMode::new(DEFAULT_SNAPSHOT_CAPACITY) {
            Ok(mode) => mode,
            // DEFAULT_SNAPSHOT_CAPACITY is not 0, so `new` cannot fail.
            Err(_) => unreachable!("DEFAULT_SNAPSHOT_CAPACITY is positive"),
        }
    }

    /// Whether the match has used any sandbox command: `false` until the first
    /// [`SandboxMode::execute`] call, then `true` for good.
    #[must_use]
    pub fn sandboxed(&self) -> bool {
        self.sandboxed
    }

    pub(crate) fn latch(&mut self) {
        self.sandboxed = true;
    }

    /// The number of decision-tick snapshots held.
    #[must_use]
    pub fn snapshots_held(&self) -> usize {
        self.store.len()
    }

    /// Records one decision-tick snapshot (`host.snapshot()`) into the store, dropping the
    /// oldest when full. Does not set the flag.
    pub fn record_tick<H: SandboxHost<Snapshot = S>>(&mut self, host: &H) {
        self.store.record(&host.snapshot());
    }

    /// Executes one sandbox request (REQ-API-003).
    ///
    /// 1. The flag is set first, before anything can fail; it stays set whatever happens.
    /// 2. `before = host.snapshot()` is taken.
    /// 3. `RewindToSnapshot { ticks }` rewinds a copy of the store by `ticks` and restores the
    ///    returned snapshot into the host (`host.apply` is not called); a rewind error is
    ///    `SandboxError::Snapshot` with the host untouched. Every other command is passed to
    ///    `host.apply` exactly once.
    /// 4. If `run_sba_and_triggers_after` is set, `host.run_sba_and_triggers()` runs exactly once
    ///    after the command succeeded.
    /// 5. On any error the host is restored to `before`, the store is left as it was, and the
    ///    error is returned. On success the rewound store is committed.
    ///
    /// # Errors
    /// The first error of the rewind, `apply` or the settle.
    pub fn execute<H: SandboxHost<Snapshot = S>>(
        &mut self,
        host: &mut H,
        request: &SandboxRequest,
    ) -> Result<SandboxOutcome, SandboxError> {
        // Latched at entry: any use of a sandbox command marks the match (SRS 13.3).
        self.sandboxed = true;
        let before = host.snapshot();
        let mut rewound: Option<SnapshotStore<S>> = None;
        let spawned = if let SandboxCommand::RewindToSnapshot { ticks } = &request.command {
            // Clone-then-commit: the live store changes only when the whole call succeeds.
            let mut store = self.store.clone();
            let snapshot = store.rewind(*ticks)?;
            host.restore(snapshot);
            rewound = Some(store);
            None
        } else {
            match host.apply(&request.command) {
                Ok(applied) => applied.spawned,
                Err(e) => {
                    host.restore(before);
                    return Err(e);
                }
            }
        };
        if request.run_sba_and_triggers_after
            && let Err(e) = host.run_sba_and_triggers()
        {
            host.restore(before);
            return Err(e);
        }
        if let Some(store) = rewound {
            self.store = store;
        }
        Ok(SandboxOutcome {
            sandboxed: true,
            ran_sba_and_triggers: request.run_sba_and_triggers_after,
            spawned,
        })
    }
}

pub(crate) fn combined(
    permanent: &crate::permanent::Permanent,
    defs: &std::collections::BTreeMap<
        fineprint_base::ids::CardId,
        fineprint_dsl::card::CardDefinitionDSL,
    >,
    query: crate::layouts::LayoutQuery,
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
) -> Option<crate::objects::Characteristics> {
    use crate::layouts::{MeldedPair, MergedComponent, MergedPermanent};
    let parts = &permanent.components;
    if permanent.melded {
        return MeldedPair::new(defs.get(parts.first()?)?, defs.get(parts.get(1)?)?)
            .ok()?
            .characteristics(vocab)
            .ok();
    }
    let components = parts
        .iter()
        .map(|card| {
            let def = defs.get(card)?;
            Some(MergedComponent {
                def,
                query,
                is_token: matches!(
                    def.layout,
                    fineprint_dsl::card::LayoutBehavior::Token
                        | fineprint_dsl::card::LayoutBehavior::DfcToken
                ),
                face_up: !permanent.hidden_parts.contains(card),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    MergedPermanent::new(components, true)
        .ok()?
        .live_characteristics(vocab)
        .ok()
}
