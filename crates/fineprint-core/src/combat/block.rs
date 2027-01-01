// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The declare-blockers step (REQ-TURN-002; CR 509.1, 506.4, 506.5, 734.1): who can block
//! what, the constraint solver for restrictions (evasion included), requirements and block
//! capacity, block costs and the declaration as one reversible action, and the blocking and
//! "becomes blocked" bookkeeping.
//!
//! # Seam
//!
//! Everything is written against [`BlockHost`], an object-safe, card-agnostic seam (R4): the
//! host supplies the [`RuleSet`] of pass B, the one defending player declaring, the creatures
//! that player controls ([`BlockCandidate`]), the attacking creatures that player may block and
//! the evaluation of the selectors of the block rule effects. The solver consults only the rule
//! kinds `BLOCK_RESTRICTION`, `BLOCK_REQUIREMENT`, `BLOCK_COST` and `BLOCK_CAPACITY` applying to
//! the defending player ([`RuleSet::applying`]), and `EVASION` (SRS 14.4.3), read through
//! [`RuleSet::entries`] because an evasion ability is a static ability of the attacking creature,
//! not tied to a player. Keyword macros (flying, menace, shadow, protection, ...) compile to
//! these kinds; the solver never reads a keyword. Which players are defending, their order
//! (CR 802.4), range of influence and a team's single combined block belong to the host: each
//! call handles one defending player.
//!
//! # Parameter conventions (untrusted JSON, R12)
//!
//! Selectors are evaluated ONLY by the host, and only when the param is present:
//! `"blockers"` by [`BlockHost::blocker_matches`], `"attackers"` by
//! [`BlockHost::attacker_matches`], `"blockedOnlyBy"` by [`BlockHost::pair_matches`]. An absent
//! `"blockers"` or `"attackers"` selects every creature (the host is not called).
//!
//! - `BLOCK_RESTRICTION` without `"notAlone"`: "the selected blockers can't block the selected
//!   attackers" (a pair restriction, CR 509.1b). With `"notAlone": true`: "a selected blocker
//!   can't be declared if it would be the only declared blocker" (a group restriction, CR 506.5);
//!   `"attackers"` is ignored in this form. `"minOthers"`, `"alongside"` (asked with
//!   [`BlockHost::blocker_alongside`]) and `"onlyAlone"` as for `ATTACK_RESTRICTION`. A `"notAlone"` that is not `true` makes the whole
//!   entry ignored. `"maxBlockers": n`: no more than `n` of the selected blockers can block in
//!   the combat, those of every defending player together.
//! - `EVASION` (an attacking creature's restriction, CR 509.1b; cumulative): `"attackers"`
//!   selects the attacking creatures it restricts. `"blockedOnlyBy"`: a (blocker, attacker) pair
//!   with the attacker selected is allowed only if the selector selects it, read in the context
//!   of both creatures (flying/reach, shadow, fear, skulk, landwalk, ...). `"minBlockers": n` /
//!   `"maxBlockers": n` (unsigned JSON integers): a selected attacker with at least one declared
//!   blocker must have at least / at most `n` declared blockers (menace is `"minBlockers": 2`,
//!   CR 702.111b); a selected attacker with no blocker is never in violation. A min or max that
//!   is not an unsigned integer makes the whole entry ignored.
//! - `BLOCK_REQUIREMENT`: one requirement per (entry, selected eligible blocker), obeyed iff that
//!   blocker blocks at least one attacker the `"attackers"` selector selects (any attacker when
//!   absent). Duplicate entries count separately. A bare `"attackers"` selector preserves the
//!   each-blocker interpretation of FP-066. With `"perAttacker": true` and `"attackers"` but
//!   no `"blockers"`, one requirement per selected attacker is obeyed when at least one eligible
//!   blocker blocks it; with `"blockers"` too, when at least one of those does. `"minBlockers"` and
//!   `"maxBlockers"` beside it: obeyed when the number of those that block it is in the range. Malformed per-attacker entries are ignored.
//! - `BLOCK_COST`: the cost list is [`RuleModification::cost`](fineprint_dsl::ability::RuleModification)
//!   (an entry without a non-empty cost list has no effect). `"per": "EACH_BLOCK"` charges it
//!   once per declared (blocker, attacker) pair with both selected; `"EACH_BLOCKER"` (the
//!   default; any other value or none is read as it) once per declared blocker the entry selects
//!   that blocks at least one attacker the entry selects. Entries in application order, blocker
//!   then attacker ascending within an entry.
//! - `BLOCK_CAPACITY`: `"blockers"` (default all); `"max": "UNBOUNDED"` (any number),
//!   `"max": n` (capacity `n`), `"additional": n` (adds `n` to the default of 1); `n` an
//!   unsigned JSON integer. The capacity is unbounded if any applying entry selecting the blocker
//!   says so; otherwise the greater of 1 plus the sum of the `"additional"` of the entries
//!   selecting it and the largest `"max"` integer selecting it. An entry with a malformed
//!   `"max"` or `"additional"` is ignored. The default of 1 is CR 509.1a ("chooses one creature
//!   for it to block"); the CR has no capacity rule, so capacity is data.
//!
//! Unknown keys are ignored (the SRS example `"rule": "CANT_BLOCK"` is one); nothing in a param
//! ever panics.
//!
//! # Legality and the maximum (CR 509.1a-c)
//!
//! [`check_block_declaration`] reports the first failure in the order: eligibility (CR 509.1a:
//! a candidate, untapped, not a battle; ascending blocker), attacker legality (CR 509.1a, 802.4a:
//! the attacker is in [`BlockHost::attackers`]; ascending blocker then attacker), capacity
//! (ascending blocker), restrictions (CR 509.1b: `BLOCK_RESTRICTION` and `EVASION` entries
//! together, in application order across kinds, [`RuleSet::position`]), then requirements
//! (CR 509.1c). [`max_block_requirements`] is the maximum of [`block_requirements_obeyed`] over
//! every declaration that satisfies CR 509.1a-b and needs no block cost (CR 509.1c: a cost is
//! never obligatory). A declaration paying a cost voluntarily may obey more than the maximum; it
//! is illegal only if it obeys fewer.
//!
//! **Exactness and complexity.** The score separates into a term per blocker and a term per
//! constrained attacker with a nonzero blocker count, so the maximum is an exact
//! dynamic programme over the eligible blockers in ascending id order. Its state is, for each
//! *constrained* attacker (one with a per-attacker requirement, a binding `"minBlockers"` of 2 or more or any
//! `"maxBlockers"`), its number of blockers so far, capped at the largest binding bound and
//! pruned as soon as it exceeds the smallest `"maxBlockers"`; plus, for each
//! restriction about company, how much of it is declared and needed. A
//! blocker's options are its subsets of cost-free allowed attackers within its capacity; the
//! unconstrained attackers only matter through the requirements they satisfy, so they are
//! grouped by that profile and options with the same effect on the state are merged (best score
//! kept). The worst case is `O(B × S × 2^K × 2^R)` for `B` blockers, `S ≤ (B + 2) × Π(c_a + 1)`
//! states (`c_a` the cap of constrained attacker `a`), `K` constrained attackers a blocker may
//! block and `R` requirements on one blocker: polynomial for a bounded number of constrained
//! attackers and requirements per blocker, exponential in them (the general problem is
//! NP-hard). Typical boards (a few menace attackers, a few requirements) take milliseconds; the
//! answer is never approximated.
//!
//! **Determinism (R3).** Only `Vec`, `BTreeMap` and `BTreeSet`; no floats; every iteration is in
//! ascending id or application order, so the output never depends on the host's list order.
//!
//! # The declaration (CR 509.1d-i)
//!
//! [`declare_blockers`] is one reversible action (CR 509.1, 734.1): check, total block cost
//! locked in and paid through [`pay_total_cost`] (CR 509.1d-f), then each declared blocker still
//! controlled by the defending player becomes a blocking creature (CR 509.1g), each attacker
//! with a declared blocker becomes blocked and the others unblocked (CR 509.1h), and the
//! block triggers are queued (CR 509.1i, 509.2a). There is no damage-assignment-order step or
//! prompt (SRS 5.2 step 4): the only choices are the `DECLARE_BLOCKERS` payload
//! ([`declare_blockers_payload`]) and the payment choices of [`pay_total_cost`]. A blocked
//! creature stays blocked even if all its blockers are removed from combat (CR 509.1h,
//! [`apply_blocks`]).
//!
//! # Scope
//!
//! Out of scope: a creature put onto the battlefield blocking (CR 509.4, 509.4b), creatures put
//! onto the battlefield attacking, banding, and the CR 803 variants. They belong to later units.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::{CostAST, RuleKind};
use serde_json::Value;

use super::attack::{Company, Paid, pay_attack_cost, total_attack_cost, undo};
use crate::casting::{CostError, LockedCost, PayRolledBack, PayState};
#[cfg(doc)]
use crate::casting::{PayStopReason, pay_total_cost};
use crate::choice::{ChoiceContext, ChoiceError, ChoicePayload, Interrupt};
use crate::layers::{RuleEntry, RuleSet};
use crate::permanent::{PermanentError, Permanents};
use crate::txn::Transactions;

/// The `"blockers"` selector param.
const BLOCKERS: &str = "blockers";
/// The `"attackers"` selector param.
const ATTACKERS: &str = "attackers";
/// The `"alongside"` group restriction param.
const ALONGSIDE: &str = "alongside";
/// The `"blockedOnlyBy"` pair selector of `EVASION`.
const BLOCKED_ONLY_BY: &str = "blockedOnlyBy";
/// The `"minBlockers"` param of `EVASION`.
const MIN_BLOCKERS: &str = "minBlockers";
/// The `"blockedByAll"` param of `EVASION`: it can't be blocked unless every creature that the
/// defending player controls blocks it, tapped ones included.
const BLOCKED_BY_ALL: &str = "blockedByAll";
/// The `"ignoreLandwalk"` param of `EVASION`: a land type or `ALL`, with `"blockers"` only for the
/// selected creatures.
const IGNORE_LANDWALK: &str = "ignoreLandwalk";
/// The `"maxBlockers"` param of `EVASION`.
const MAX_BLOCKERS: &str = "maxBlockers";
/// The `"per"` param of `BLOCK_COST`.
const PER: &str = "per";
/// The `"per"` value charging each declared (blocker, attacker) pair.
const PER_EACH_BLOCK: &str = "EACH_BLOCK";
/// The `"max"` param of `BLOCK_CAPACITY`.
const MAX: &str = "max";
/// The `"additional"` param of `BLOCK_CAPACITY`.
const ADDITIONAL: &str = "additional";
/// The `"max"` value meaning any number.
const UNBOUNDED: &str = "UNBOUNDED";

/// One creature the defending player controls, with the facts only the state knows
/// (REQ-TURN-002; CR 509.1a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockCandidate {
    /// The creature.
    pub id: ObjectId,
    /// Whether it is tapped (CR 509.1a: blockers must be untapped).
    pub tapped: bool,
    /// Whether it is also a battle (CR 509.1a: it can't block).
    pub is_battle: bool,
}

/// The host seam of the declare-blockers solver (REQ-TURN-002). Object-safe: used as
/// `&dyn BlockHost`. Card-agnostic: the solver never branches on a card id or name (R4).
/// Selector JSON is untrusted (R12): a selector the host can't read selects nothing.
pub trait BlockHost {
    /// The rule set of pass B (CR 613.11) in force now.
    fn rule_set(&self) -> &RuleSet;

    /// The one defending player declaring blockers (CR 509.1). CR 802.4 and 805.10d team
    /// handling is the host's job.
    fn defending_player(&self) -> PlayerId;

    /// The creatures the defending player controls (CR 802.4a), in any order. An id listed more
    /// than once is merged conservatively: eligible only if every listing is.
    fn candidates(&self) -> Vec<BlockCandidate>;

    /// The attacking creatures this defending player may block: those attacking that player, a
    /// luminary they control or a battle they protect (CR 509.1a, 802.4a; the host
    /// filters). Any order; duplicates collapse.
    fn attackers(&self) -> Vec<ObjectId>;

    /// Whether the entry's `"blockers"` selector selects `blocker`. Called only when the param
    /// is present.
    fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool;

    /// Whether the entry's `"attackers"` selector selects `attacker`. Called only when the param
    /// is present.
    fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool;

    /// Whether the `"blockedOnlyBy"` selector of an `EVASION` entry allows `blocker` to block
    /// `attacker`, read in the context of both creatures (CR 509.1b). Called only when the param
    /// is present.
    fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, attacker: ObjectId) -> bool;

    /// Whether the entry's `"alongside"` selector selects `blocker`. Called only when the param
    /// is present.
    fn blocker_alongside(&self, _entry: &RuleEntry, _blocker: ObjectId) -> bool {
        false
    }

    /// How many creatures of other defending players that the entry's `"blockers"` selector
    /// selects (all if absent) are blocking already.
    fn blocking_already(&self, _entry: &RuleEntry) -> u64 {
        0
    }
}

/// A proposed block declaration: each blocker with the attackers it blocks (SRS 5.2 step 1).
/// An entry with an empty set means "not blocking" and is ignored by every function.
pub type BlockDeclaration = BTreeMap<ObjectId, BTreeSet<ObjectId>>;

/// The eligible blockers with the attackers each can block and its capacity, and the maximum
/// number of requirements that can be obeyed (REQ-TURN-002; the `DECLARE_BLOCKERS` payload,
/// SRS 15.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockOptions {
    /// Each eligible blocker with at least one attacker it can individually block, ascending
    /// id; its attackers ascending; its capacity capped at the length of that list.
    pub blockers: Vec<(ObjectId, Vec<ObjectId>, u64)>,
    /// [`max_block_requirements`].
    pub max_requirements: u64,
}

/// Why a block declaration is illegal (CR 509.1, 734.1). Reported for the first failure in the
/// order of the variants.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlockIllegal {
    /// The creature can't block (CR 509.1a): not a candidate, tapped, or a battle.
    NotEligible(ObjectId),
    /// The blocker (first) can't block that attacker (second): it is not attacking this
    /// defending player, a luminary they control or a battle they protect (CR 509.1a,
    /// 802.4a).
    IllegalAttacker(ObjectId, ObjectId),
    /// The blocker blocks more attackers than its capacity (CR 509.1a; `BLOCK_CAPACITY`).
    OverCapacity {
        /// The blocker.
        blocker: ObjectId,
        /// Its capacity.
        capacity: u64,
    },
    /// The `BLOCK_RESTRICTION` or `EVASION` entry is disobeyed (CR 509.1b).
    RestrictionDisobeyed(EffectId),
    /// Fewer requirements are obeyed than the maximum (CR 509.1c).
    FewerRequirementsThanMax {
        /// Requirements this declaration obeys.
        obeyed: u64,
        /// The maximum without breaking a restriction or paying a cost.
        max: u64,
    },
}

/// The trigger events of a block declaration (REQ-TURN-002; CR 509.1i, 509.3a-d), built from
/// the declared blockers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockEvents {
    /// One entry per declared blocker, ascending ("whenever ... blocks", CR 509.3a).
    pub blocks: Vec<ObjectId>,
    /// `(blocker, attacker)` per declared block, ascending ("blocks a creature", CR 509.3b).
    pub blocks_creature: Vec<(ObjectId, ObjectId)>,
    /// One entry per attacker with at least one declared blocker, ascending ("becomes
    /// blocked", CR 509.3c).
    pub becomes_blocked: Vec<ObjectId>,
    /// `(attacker, blocker)` per declared block, ascending ("becomes blocked by a creature",
    /// CR 509.3d).
    pub blocked_by: Vec<(ObjectId, ObjectId)>,
}

/// The host operations of [`declare_blockers`] (REQ-TURN-002; CR 509.1d-i).
///
/// [`PayState`] pays the block costs through [`pay_total_cost`], run on a copy of the state
/// whose cast hooks are no-ops: [`PayState::record_cast`] and [`PayState::queue_cast_triggers`]
/// of the host are never called (no spell is cast). Durable steps of the payment (CR 734.1) are
/// replayed on the caller's transactions. [`PayState::purpose`], [`PayState::pay_cost_item`] and
/// [`PayState::payment_methods`] receive the lowest-id declared blocker as their `stack_object`.
pub trait BlockState: PayState + BlockHost {
    /// Makes `blocker` a blocking creature blocking `attackers` (CR 509.1g).
    fn set_blocking(&mut self, blocker: ObjectId, attackers: &BTreeSet<ObjectId>);

    /// Attacking band still in combat, including the attacked member (CR 702.22f,h).
    fn attacking_band(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
        BTreeSet::from([attacker])
    }

    /// Makes `attacker` a blocked (`true`) or unblocked (`false`) creature (CR 509.1h).
    fn set_blocked(&mut self, attacker: ObjectId, blocked: bool);

    /// Puts the abilities that trigger on blockers being declared into the waiting queue
    /// (CR 509.1i, 509.2a). Called once, only if the declaration has at least one blocker.
    fn queue_block_triggers(&mut self, events: &BlockEvents);
}

/// The result of [`declare_blockers`] (REQ-TURN-002).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlockOutcome {
    /// The declaration is done (CR 509.1g-i).
    Declared {
        /// The attackers with at least one declared blocker, ascending (CR 509.1h).
        blocked: Vec<ObjectId>,
        /// The other attackers this defending player could block, ascending (CR 509.1h).
        unblocked: Vec<ObjectId>,
    },
    /// The declaration is illegal (CR 509.1); nothing changed.
    Illegal(BlockIllegal),
    /// The costs could not be paid: the whole declaration was reversed (CR 509.1, 734.1).
    RolledBack(PayRolledBack),
    /// The player cancelled in the payment window: the same reversal (CR 734.1).
    Cancelled(PayRolledBack),
}

// ---------------------------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------------------------

/// A parsed `BLOCK_RESTRICTION` entry.
#[derive(Clone, Copy)]
enum Restriction<'h> {
    /// "The selected blockers can't block the selected attackers" (CR 509.1b).
    Pair(&'h RuleEntry),
    /// What a selected blocker needs of the other blockers, or the most selected blockers of the
    /// combat (CR 506.5, 509.1b).
    Alone(&'h RuleEntry, Company),
}

impl<'h> Restriction<'h> {
    /// Parses `entry`; `None` when it is malformed (ignored, R12).
    fn parse(host: &dyn BlockHost, entry: &'h RuleEntry) -> Option<Restriction<'h>> {
        if let Some(most) = optional_u64(entry, MAX_BLOCKERS)? {
            // The blockers that other defending players have declared count too (CR 802.4).
            let left = most.saturating_sub(host.blocking_already(entry));
            let left = u32::try_from(left).unwrap_or(u32::MAX);
            return Some(Restriction::Alone(entry, Company::AtMost(left)));
        }
        Some(match Company::parse(&entry.modification.params)? {
            None => Restriction::Pair(entry),
            Some(company) => Restriction::Alone(entry, company),
        })
    }
}

/// A parsed `EVASION` entry (CR 509.1b).
#[derive(Clone, Copy)]
struct Evasion<'h> {
    entry: &'h RuleEntry,
    /// Whether `"blockedOnlyBy"` is present.
    only_by: bool,
    /// `"minBlockers"`.
    min: Option<u64>,
    /// `"maxBlockers"`.
    max: Option<u64>,
    /// Whether this is a landwalk that certain blockers ignore ([`Model::walked_past`]).
    walk: Option<&'h str>,
}

/// An optional unsigned integer param: `Some(None)` when absent, `None` when malformed.
fn optional_u64(entry: &RuleEntry, key: &str) -> Option<Option<u64>> {
    match entry.modification.params.get(key) {
        None => Some(None),
        Some(v) => v.as_u64().map(Some),
    }
}

impl<'h> Evasion<'h> {
    /// Parses `entry` for a defending player with `creatures` creatures; `None` when a bound is
    /// malformed (ignored, R12).
    fn parse(entry: &'h RuleEntry, creatures: u64) -> Option<Evasion<'h>> {
        let mut min = optional_u64(entry, MIN_BLOCKERS)?;
        match entry.modification.params.get(BLOCKED_BY_ALL) {
            None => (),
            Some(Value::Bool(true)) => min = Some(min.unwrap_or(0).max(creatures)),
            Some(_) => return None,
        }
        Some(Evasion {
            entry,
            only_by: entry.modification.params.contains_key(BLOCKED_ONLY_BY),
            min,
            max: optional_u64(entry, MAX_BLOCKERS)?,
            walk: entry
                .modification
                .params
                .get("landwalk")
                .and_then(Value::as_str),
        })
    }

    /// CR 509.1b, 609.4. Whether `blocker` can block as though the landwalk weren't there, by one
    /// of the rules `lifts`.
    fn walked_past(&self, host: &dyn BlockHost, lifts: &[&RuleEntry], blocker: ObjectId) -> bool {
        self.walk.is_some_and(|land| {
            lifts.iter().any(|e| {
                let ignored = e.modification.params.get(IGNORE_LANDWALK);
                ignored.is_some_and(|v| v == "ALL" || v == land)
                    && selects_blocker(host, e, blocker)
            })
        })
    }
}

/// A CR 509.1b check, in application order across kinds.
#[derive(Clone, Copy)]
enum Check<'h> {
    Restriction(Restriction<'h>),
    Evasion(Evasion<'h>),
}

/// The `"randomPiles"` param of `BLOCK_REQUIREMENT`: instead of declaring blockers, the defending
/// player divides creatures into piles, and chance gives each attacker one of them.
pub(crate) const RANDOM_PILES: &str = "randomPiles";

/// Whether a `BLOCK_REQUIREMENT` with [`RANDOM_PILES`] applies to the defending player.
pub(crate) fn piles_at_random(host: &dyn BlockHost) -> bool {
    host.rule_set()
        .applying(RuleKind::BlockRequirement, host.defending_player())
        .any(|e| e.modification.params.contains_key(RANDOM_PILES))
}

/// How a `BLOCK_COST` entry charges.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Per {
    /// Once per selected declared blocker blocking a selected attacker.
    EachBlocker,
    /// Once per declared (blocker, attacker) pair with both selected.
    EachBlock,
}

/// A parsed `BLOCK_CAPACITY` entry.
#[derive(Clone, Copy)]
struct Capacity<'h> {
    entry: &'h RuleEntry,
    unbounded: bool,
    max: Option<u64>,
    additional: u64,
}

impl<'h> Capacity<'h> {
    /// Parses `entry`; `None` when `"max"` or `"additional"` is malformed (ignored, R12).
    fn parse(entry: &'h RuleEntry) -> Option<Capacity<'h>> {
        let params = &entry.modification.params;
        let (unbounded, max) = match params.get(MAX) {
            None => (false, None),
            Some(Value::String(s)) if s == UNBOUNDED => (true, None),
            Some(v) => (false, Some(v.as_u64()?)),
        };
        let additional = optional_u64(entry, ADDITIONAL)?.unwrap_or(0);
        Some(Capacity {
            entry,
            unbounded,
            max,
            additional,
        })
    }
}

/// The least and the greatest number of blockers with which a requirement is obeyed.
type Range = (u64, Option<u64>);

/// The range of a `"perAttacker"` requirement; `None` when it is malformed or empty.
fn blocker_range(entry: &RuleEntry) -> Option<Range> {
    let least = optional_u64(entry, MIN_BLOCKERS)?.unwrap_or(1);
    let most = optional_u64(entry, MAX_BLOCKERS)?;
    (least > 0 && most.is_none_or(|most| most >= least)).then_some((least, most))
}

fn in_range((least, most): Range, n: u64) -> bool {
    n >= least && most.is_none_or(|most| n <= most)
}

/// Everything the solver reads from the host, gathered once.
struct Model<'h> {
    host: &'h dyn BlockHost,
    /// The eligible blockers (CR 509.1a), ascending.
    eligible: BTreeSet<ObjectId>,
    /// The attackers this defending player may block (CR 509.1a, 802.4a), ascending.
    attackers: BTreeSet<ObjectId>,
    /// The CR 509.1b checks in application order.
    checks: Vec<Check<'h>>,
    /// The applying pair restrictions, in application order.
    pairs: Vec<&'h RuleEntry>,
    /// The applying restrictions about company, in application order.
    alones: Vec<(&'h RuleEntry, Company)>,
    /// The evasion entries, in application order.
    evasions: Vec<Evasion<'h>>,
    /// The rules that let certain blockers ignore a landwalk.
    walk_lifts: Vec<&'h RuleEntry>,
    /// The applying requirements, in application order.
    requirements: Vec<&'h RuleEntry>,
    /// The number of requirements satisfied by blocking each attacker at least once.
    per_attacker: BTreeMap<ObjectId, u64>,
    /// The requirements that name or count the blockers too: obeyed once by each attacker that
    /// enough of those creatures block.
    by_quality: Vec<(ObjectId, &'h RuleEntry, Range)>,
    /// The applying block costs with a cost list, in application order.
    costs: Vec<(&'h RuleEntry, Per)>,
    /// The applying well-formed capacity entries.
    capacities: Vec<Capacity<'h>>,
}

/// Whether `entry`'s `"blockers"` selector selects `blocker` (absent: every creature).
fn selects_blocker(host: &dyn BlockHost, entry: &RuleEntry, blocker: ObjectId) -> bool {
    !entry.modification.params.contains_key(BLOCKERS) || host.blocker_matches(entry, blocker)
}

/// Whether `entry`'s `"attackers"` selector selects `attacker` (absent: every creature).
fn selects_attacker(host: &dyn BlockHost, entry: &RuleEntry, attacker: ObjectId) -> bool {
    !entry.modification.params.contains_key(ATTACKERS) || host.attacker_matches(entry, attacker)
}

/// Whether `blocker` is company in a restriction with [`Company`].
fn is_company(host: &dyn BlockHost, entry: &RuleEntry, blocker: ObjectId) -> bool {
    !entry.modification.params.contains_key(ALONGSIDE) || host.blocker_alongside(entry, blocker)
}

/// The non-empty entries of `declaration` (an empty set means "not blocking").
fn declared(
    declaration: &BlockDeclaration,
) -> impl Iterator<Item = (ObjectId, &BTreeSet<ObjectId>)> {
    declaration
        .iter()
        .filter(|(_, set)| !set.is_empty())
        .map(|(&b, set)| (b, set))
}

/// The number of declared blockers of each blocked attacker.
fn blocker_counts(declaration: &BlockDeclaration) -> BTreeMap<ObjectId, u64> {
    let mut counts: BTreeMap<ObjectId, u64> = BTreeMap::new();
    for (_, set) in declared(declaration) {
        for &a in set {
            let n = counts.entry(a).or_insert(0);
            *n = n.saturating_add(1);
        }
    }
    counts
}

/// A length as a `u64`.
fn len64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

impl<'h> Model<'h> {
    fn new(host: &'h dyn BlockHost) -> Model<'h> {
        let rules: &'h RuleSet = host.rule_set();
        let defender = host.defending_player();
        // CR 509.1a: untapped and not a battle; duplicates merged conservatively.
        let mut ok: BTreeMap<ObjectId, bool> = BTreeMap::new();
        for c in host.candidates() {
            let fine = !c.tapped && !c.is_battle;
            let slot = ok.entry(c.id).or_insert(true);
            *slot = *slot && fine;
        }
        let creatures = len64(ok.len());
        let eligible = ok
            .into_iter()
            .filter(|&(_, f)| f)
            .map(|(id, _)| id)
            .collect();
        let attackers: BTreeSet<_> = host.attackers().into_iter().collect();

        let restrictions: Vec<Restriction<'h>> = rules
            .applying(RuleKind::BlockRestriction, defender)
            .filter_map(|e| Restriction::parse(host, e))
            .collect();
        // CR 509.1b, 609.4, 702.14. A permission to ignore one
        // landwalk leaves the keyword itself and other evasions intact.
        let ignored: BTreeSet<_> = rules
            .applying(RuleKind::Evasion, defender)
            .filter(|e| !e.modification.params.contains_key(BLOCKERS))
            .filter_map(|e| e.modification.params.get(IGNORE_LANDWALK)?.as_str())
            .collect();
        let walk_lifts: Vec<&'h RuleEntry> = rules
            .applying(RuleKind::Evasion, defender)
            .filter(|e| {
                let params = &e.modification.params;
                params.contains_key(BLOCKERS) && params.contains_key(IGNORE_LANDWALK)
            })
            .collect();
        // REQ-DSL-013. `players` names the defending players that evasion binds.
        let evasions: Vec<Evasion<'h>> = rules
            .applying(RuleKind::Evasion, defender)
            .filter(|e| {
                !e.modification
                    .params
                    .get("landwalk")
                    .and_then(|v| v.as_str())
                    .is_some_and(|land| ignored.contains("ALL") || ignored.contains(land))
            })
            .filter_map(|e| Evasion::parse(e, creatures))
            .collect();
        // CR 509.1b: restrictions of both kinds, in application order across kinds.
        let mut keyed: Vec<((usize, EffectId), Check<'h>)> = restrictions
            .iter()
            .map(|&r| {
                let e = match r {
                    Restriction::Pair(e) | Restriction::Alone(e, _) => e,
                };
                (e, Check::Restriction(r))
            })
            .chain(evasions.iter().map(|&v| (v.entry, Check::Evasion(v))))
            .map(|(e, c)| ((rules.position(e.id).unwrap_or(usize::MAX), e.id), c))
            .collect();
        keyed.sort_by_key(|a| a.0);
        let checks = keyed.into_iter().map(|(_, c)| c).collect();
        let pairs = restrictions
            .iter()
            .filter_map(|r| match *r {
                Restriction::Pair(e) => Some(e),
                Restriction::Alone(..) => None,
            })
            .collect();
        let alones = restrictions
            .iter()
            .filter_map(|r| match *r {
                Restriction::Alone(e, company) => Some((e, company)),
                Restriction::Pair(_) => None,
            })
            .collect();
        let mut requirements = Vec::new();
        let mut per_attacker = BTreeMap::<ObjectId, u64>::new();
        let mut by_quality = Vec::new();
        for entry in rules.applying(RuleKind::BlockRequirement, defender) {
            let params = &entry.modification.params;
            if params.contains_key(super::attack::DECLARED_BY) || params.contains_key(RANDOM_PILES)
            {
                continue;
            }
            match params.get("perAttacker") {
                None => requirements.push(entry),
                Some(Value::Bool(true))
                    if params.contains_key(ATTACKERS)
                        && [BLOCKERS, MIN_BLOCKERS, MAX_BLOCKERS]
                            .iter()
                            .any(|key| params.contains_key(*key)) =>
                {
                    let Some(range) = blocker_range(entry) else {
                        continue;
                    };
                    let picked = attackers
                        .iter()
                        .filter(|&&id| selects_attacker(host, entry, id));
                    by_quality.extend(picked.map(|&id| (id, entry, range)));
                }
                Some(Value::Bool(true)) if params.contains_key(ATTACKERS) => {
                    for &id in &attackers {
                        if selects_attacker(host, entry, id) {
                            let score = per_attacker.entry(id).or_default();
                            *score = score.saturating_add(1);
                        }
                    }
                }
                _ => (),
            }
        }
        // Nobody declares, so nothing has to be declared.
        if piles_at_random(host) {
            requirements.clear();
            per_attacker.clear();
            by_quality.clear();
        }
        let costs = rules
            .applying(RuleKind::BlockCost, defender)
            .filter(|e| e.modification.cost.as_ref().is_some_and(|c| !c.is_empty()))
            .map(|e| {
                let per = match e.modification.params.get(PER).and_then(Value::as_str) {
                    Some(PER_EACH_BLOCK) => Per::EachBlock,
                    _ => Per::EachBlocker,
                };
                (e, per)
            })
            .collect();
        let capacities = rules
            .applying(RuleKind::BlockCapacity, defender)
            .filter_map(Capacity::parse)
            .collect();
        Model {
            host,
            eligible,
            attackers,
            checks,
            pairs,
            alones,
            evasions,
            walk_lifts,
            requirements,
            per_attacker,
            by_quality,
            costs,
            capacities,
        }
    }

    /// The capacity of `blocker`; `None` is unbounded (CR 509.1a default 1; `BLOCK_CAPACITY`).
    fn capacity(&self, blocker: ObjectId) -> Option<u64> {
        let mut additional: u64 = 0;
        let mut largest_max: u64 = 0;
        for c in &self.capacities {
            if !selects_blocker(self.host, c.entry, blocker) {
                continue;
            }
            if c.unbounded {
                return None;
            }
            additional = additional.saturating_add(c.additional);
            if let Some(m) = c.max {
                largest_max = largest_max.max(m);
            }
        }
        Some(additional.saturating_add(1).max(largest_max))
    }

    /// CR 509.1b: whether a pair restriction or an evasion `"blockedOnlyBy"` forbids `blocker`
    /// blocking `attacker`.
    fn pair_forbidden(&self, blocker: ObjectId, attacker: ObjectId) -> Option<EffectId> {
        let host = self.host;
        if let Some(e) = self
            .pairs
            .iter()
            .find(|e| selects_blocker(host, e, blocker) && selects_attacker(host, e, attacker))
        {
            return Some(e.id);
        }
        self.evasions
            .iter()
            .find(|v| {
                v.only_by
                    && selects_attacker(host, v.entry, attacker)
                    && !host.pair_matches(v.entry, blocker, attacker)
                    && !v.walked_past(host, &self.walk_lifts, blocker)
            })
            .map(|v| v.entry.id)
    }

    /// CR 509.1c second sentence: whether blocking `attacker` with `blocker` needs a cost.
    fn cost_gated(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        self.costs.iter().any(|(e, _)| {
            selects_blocker(self.host, e, blocker) && selects_attacker(self.host, e, attacker)
        })
    }

    /// The attackers `blocker` may individually block, ascending (CR 509.1a-b).
    fn allowed(&self, blocker: ObjectId) -> Vec<ObjectId> {
        self.attackers
            .iter()
            .copied()
            .filter(|&a| self.pair_forbidden(blocker, a).is_none())
            .collect()
    }

    /// The requirements obeyed by `blocker` blocking `set` (CR 509.1c).
    fn score(&self, blocker: ObjectId, set: &BTreeSet<ObjectId>) -> u64 {
        if set.is_empty() || !self.eligible.contains(&blocker) {
            return 0;
        }
        let host = self.host;
        len64(
            self.requirements
                .iter()
                .filter(|e| {
                    selects_blocker(host, e, blocker)
                        && set.iter().any(|&a| selects_attacker(host, e, a))
                })
                .count(),
        )
    }

    /// The number of requirements `declaration` obeys.
    fn obeyed(&self, declaration: &BlockDeclaration) -> u64 {
        let by_attacker = self.per_attacker.iter().filter_map(|(id, &score)| {
            declared(declaration)
                .any(|(b, set)| self.eligible.contains(&b) && set.contains(id))
                .then_some(score)
        });
        let by_quality = self.by_quality.iter().filter_map(|(id, entry, range)| {
            let blocking = declared(declaration).filter(|(b, set)| {
                self.eligible.contains(b)
                    && set.contains(id)
                    && selects_blocker(self.host, entry, *b)
            });
            in_range(*range, len64(blocking.count())).then_some(1)
        });
        declared(declaration)
            .map(|(b, set)| self.score(b, set))
            .chain(by_attacker)
            .chain(by_quality)
            .fold(0, u64::saturating_add)
    }

    /// CR 509.1b: the first disobeyed restriction in application order.
    fn disobeyed(&self, declaration: &BlockDeclaration) -> Option<EffectId> {
        let host = self.host;
        let blocks: Vec<(ObjectId, ObjectId)> = declared(declaration)
            .flat_map(|(b, set)| set.iter().map(move |&a| (b, a)))
            .collect();
        let blockers: Vec<ObjectId> = declared(declaration).map(|(b, _)| b).collect();
        let counts = blocker_counts(declaration);
        self.checks.iter().find_map(|check| match *check {
            Check::Restriction(Restriction::Pair(e)) => blocks
                .iter()
                .any(|&(b, a)| selects_blocker(host, e, b) && selects_attacker(host, e, a))
                .then_some(e.id),
            // CR 506.5: the company of a selected creature.
            Check::Restriction(Restriction::Alone(e, company)) => (!company.obeyed(
                blockers
                    .iter()
                    .map(|&b| (selects_blocker(host, e, b), is_company(host, e, b))),
            ))
            .then_some(e.id),
            Check::Evasion(v) => {
                let pair_broken = v.only_by
                    && blocks.iter().any(|&(b, a)| {
                        selects_attacker(host, v.entry, a)
                            && !host.pair_matches(v.entry, b, a)
                            && !v.walked_past(host, &self.walk_lifts, b)
                    });
                // CR 702.111b and the like: bounds on the number of blockers.
                let count_broken = (v.min.is_some() || v.max.is_some())
                    && counts.iter().any(|(&a, &k)| {
                        selects_attacker(host, v.entry, a)
                            && (v.min.is_some_and(|m| k < m) || v.max.is_some_and(|m| k > m))
                    });
                (pair_broken || count_broken).then_some(v.entry.id)
            }
        })
    }
}

// ---------------------------------------------------------------------------------------------
// The exact maximum
// ---------------------------------------------------------------------------------------------

/// The part of the solver state that is about company: [`Company::step`] of each restriction.
type Alone = Vec<u32>;

/// The bounds of one constrained attacker: `(lo, hi, cap)`.
type Bounds = (u64, Option<u64>, u64);

/// The union of two requirement masks.
fn union(a: &[bool], b: &[bool]) -> Vec<bool> {
    a.iter().zip(b).map(|(&x, &y)| x || y).collect()
}

/// The number of requirements in `mask`.
fn popcount(mask: &[bool]) -> u64 {
    len64(mask.iter().filter(|&&x| x).count())
}

/// The options of one blocker: `(constrained attackers it blocks, whether it is declared)` with
/// the best score and attackers that give it.
fn blocker_options(
    model: &Model<'_>,
    blocker: ObjectId,
    constrained: &BTreeMap<ObjectId, usize>,
) -> BTreeMap<(Vec<usize>, bool), (u64, BTreeSet<ObjectId>)> {
    let host = model.host;
    let reqs: Vec<&RuleEntry> = model
        .requirements
        .iter()
        .copied()
        .filter(|e| selects_blocker(host, e, blocker))
        .collect();
    let mask =
        |a: ObjectId| -> Vec<bool> { reqs.iter().map(|e| selects_attacker(host, e, a)).collect() };
    let cap = model
        .capacity(blocker)
        .map_or(usize::MAX, |c| usize::try_from(c).unwrap_or(usize::MAX));
    // CR 509.1c: a cost-gated block is never needed to reach the maximum.
    let usable: Vec<ObjectId> = model
        .allowed(blocker)
        .into_iter()
        .filter(|&a| !model.cost_gated(blocker, a))
        .collect();
    let mut constrained_here: Vec<(usize, ObjectId, Vec<bool>)> = Vec::new();
    let mut profiles: BTreeMap<Vec<bool>, ObjectId> = BTreeMap::new();
    for &a in &usable {
        match constrained.get(&a) {
            Some(&k) => constrained_here.push((k, a, mask(a))),
            None => {
                profiles.entry(mask(a)).or_insert(a);
            }
        }
    }
    let empty = vec![false; reqs.len()];
    // Subsets of profiles, merged by (union mask, non-empty) keeping the smallest one.
    let mut psubs: BTreeMap<(Vec<bool>, bool), Vec<ObjectId>> = BTreeMap::new();
    psubs.insert((empty.clone(), false), Vec::new());
    for (prof, &a) in &profiles {
        let mut next = psubs.clone();
        for ((m, _), set) in &psubs {
            if set.len() >= cap {
                continue;
            }
            let mut grown = set.clone();
            grown.push(a);
            let slot = next
                .entry((union(m, prof), true))
                .or_insert_with(|| grown.clone());
            if grown.len() < slot.len() {
                *slot = grown;
            }
        }
        psubs = next;
    }
    // Subsets of the constrained attackers within capacity.
    type Sub = (Vec<usize>, Vec<ObjectId>, Vec<bool>);
    let mut csubs: Vec<Sub> = vec![(Vec::new(), Vec::new(), empty)];
    for (k, a, m) in &constrained_here {
        let mut grown = Vec::new();
        for (set, ids, um) in &csubs {
            if set.len() < cap {
                let mut s = set.clone();
                s.push(*k);
                let mut ids = ids.clone();
                ids.push(*a);
                grown.push((s, ids, union(um, m)));
            }
        }
        csubs.extend(grown);
    }
    let mut options: BTreeMap<(Vec<usize>, bool), (u64, BTreeSet<ObjectId>)> = BTreeMap::new();
    for (set, ids, tmask) in csubs {
        let room = cap.saturating_sub(set.len());
        for ((pmask, nonempty), rest) in &psubs {
            if rest.len() > room {
                continue;
            }
            let is_declared = !set.is_empty() || *nonempty;
            let score = if is_declared {
                popcount(&union(&tmask, pmask))
            } else {
                0
            };
            let mut key_set = set.clone();
            key_set.sort_unstable();
            let attacked = || ids.iter().chain(rest).copied().collect();
            let best = options
                .entry((key_set, is_declared))
                .or_insert_with(|| (score, attacked()));
            if score > best.0 {
                *best = (score, attacked());
            }
        }
    }
    options
}

/// CR 509.1c: the exact maximum of the requirements obeyed over every declaration that
/// satisfies CR 509.1a-b and needs no cost (dynamic programme, see the module doc).
fn solve_max(model: &Model<'_>) -> u64 {
    solve(model, false).0
}

/// [`solve_max`], and with `trace` a declaration that reaches it.
fn solve(model: &Model<'_>, trace: bool) -> (u64, BlockDeclaration) {
    let host = model.host;
    let wanted: Vec<&RuleEntry> = model
        .requirements
        .iter()
        .copied()
        .filter(|e| model.eligible.iter().any(|&b| selects_blocker(host, e, b)))
        .collect();
    if wanted.is_empty() && model.per_attacker.is_empty() && model.by_quality.is_empty() {
        return (0, BlockDeclaration::new());
    }
    let blockers: Vec<ObjectId> = model.eligible.iter().copied().collect();
    let blocker_count = len64(blockers.len());
    // The constrained attackers and their bounds.
    let mut bounds: Vec<Bounds> = Vec::new();
    let mut bonuses = Vec::new();
    let mut constrained: BTreeMap<ObjectId, usize> = BTreeMap::new();
    for &a in &model.attackers {
        let mut lo: u64 = 0;
        let mut hi: Option<u64> = None;
        for v in &model.evasions {
            if (v.min.is_some() || v.max.is_some()) && selects_attacker(host, v.entry, a) {
                if let Some(m) = v.min {
                    lo = lo.max(m);
                }
                if let Some(m) = v.max {
                    hi = Some(hi.map_or(m, |h| h.min(m)));
                }
            }
        }
        // A bound that no number of eligible blockers can reach never binds.
        let hi = hi.filter(|&h| h < blocker_count);
        let bonus = model.per_attacker.get(&a).copied().unwrap_or(0);
        let named = model.by_quality.iter().any(|&(id, _, _)| id == a);
        // Blocks of an attacker that no requirement can count never raise the score. Only a
        // creature that can't block alone can need them, so without one its bounds don't matter.
        let counts = bonus != 0
            || named
            || !model.alones.is_empty()
            || wanted.iter().any(|e| selects_attacker(host, e, a));
        if counts && (lo >= 2 || hi.is_some() || bonus != 0 || named) {
            let cap = hi
                .map_or(lo, |h| h.max(lo))
                .max(1)
                .min(blocker_count.saturating_add(1));
            constrained.insert(a, bounds.len());
            bounds.push((lo, hi, cap));
            bonuses.push((bonus, (1, None)));
        }
    }
    // Each requirement that names or counts blockers has a place of its own.
    let mut qualities: Vec<(usize, usize, &RuleEntry)> = Vec::new();
    for &(a, entry, range) in &model.by_quality {
        if let Some(&attacker) = constrained.get(&a) {
            qualities.push((attacker, bounds.len(), entry));
            // One more than the range needs is enough to tell whether a number is in it.
            let cap = range.1.map_or(range.0, |most| most.saturating_add(1));
            bounds.push((0, None, cap.min(blocker_count.saturating_add(1))));
            bonuses.push((1, range));
        }
    }
    let mut states: BTreeMap<(Vec<u64>, Alone), u64> = BTreeMap::new();
    states.insert((vec![0; bounds.len()], vec![0; model.alones.len()]), 0);
    // With `trace`, for each blocker: how each state after it was reached.
    let mut trail = Vec::new();
    for &b in &blockers {
        let options = blocker_options(model, b, &constrained);
        let fulfils: Vec<(usize, usize)> = qualities
            .iter()
            .filter(|(_, _, entry)| selects_blocker(host, entry, b))
            .map(|&(attacker, place, _)| (attacker, place))
            .collect();
        // Of each restriction about company: whether it selects b, and whether b is company.
        let roles: Vec<(bool, bool)> = model
            .alones
            .iter()
            .map(|(e, _)| (selects_blocker(host, e, b), is_company(host, e, b)))
            .collect();
        let mut next: BTreeMap<(Vec<u64>, Alone), u64> = BTreeMap::new();
        let mut back = BTreeMap::new();
        for (state, &value) in &states {
            let (counts, alone) = state;
            'option: for ((set, is_declared), (score, attacked)) in &options {
                let mut c = counts.clone();
                for &k in set {
                    let (_, hi, cap) = bounds[k];
                    let v = c[k].saturating_add(1);
                    // Pruned: more blockers than the smallest "maxBlockers".
                    if hi.is_some_and(|h| v > h) {
                        continue 'option;
                    }
                    c[k] = v.min(cap);
                }
                for &(attacker, place) in &fulfils {
                    if set.contains(&attacker) {
                        c[place] = c[place].saturating_add(1).min(bounds[place].2);
                    }
                }
                let mut al = alone.clone();
                if *is_declared {
                    let steps = al.iter_mut().zip(&model.alones).zip(&roles);
                    for ((state, (_, company)), &(selected, counts)) in steps {
                        let Some(next) = company.step(*state, selected, counts) else {
                            continue 'option;
                        };
                        *state = next;
                    }
                }
                let total = value.saturating_add(*score);
                let key = (c, al);
                if trace && next.get(&key).is_none_or(|&best| total > best) {
                    back.insert(key.clone(), (state.clone(), attacked.clone()));
                }
                let best = next.entry(key).or_insert(0);
                *best = (*best).max(total);
            }
        }
        states = next;
        if trace {
            trail.push((b, back));
        }
    }
    let mut max = 0;
    let mut end = None;
    for (state, &value) in &states {
        let (counts, alone) = state;
        // CR 702.111b and the like: zero blockers, or at least the minimum.
        let counts_ok = counts
            .iter()
            .zip(&bounds)
            .all(|(&k, &(lo, _, _))| k == 0 || k >= lo);
        // CR 506.5.
        let mut restrictions = alone.iter().zip(&model.alones);
        let alone_ok = restrictions.all(|(&state, (_, company))| company.legal(state));
        if !(counts_ok && alone_ok) {
            continue;
        }
        let total = counts
            .iter()
            .zip(&bonuses)
            .filter_map(|(&blocked, &(score, range))| in_range(range, blocked).then_some(score))
            .fold(value, u64::saturating_add);
        if total > max {
            (max, end) = (total, Some(state));
        }
    }
    let mut witness = BlockDeclaration::new();
    let mut at = end.cloned();
    for (b, back) in trail.iter().rev() {
        let Some((from, attacked)) = at.and_then(|s| back.get(&s)) else {
            break;
        };
        if !attacked.is_empty() {
            witness.insert(*b, attacked.clone());
        }
        at = Some(from.clone());
    }
    (max, witness)
}

// ---------------------------------------------------------------------------------------------
// Public functions
// ---------------------------------------------------------------------------------------------

/// The eligible blockers with the attackers each can individually block and its capacity, and
/// the maximum number of requirements (REQ-TURN-002; CR 509.1a-c, 802.4a).
///
/// A blocker is listed iff it is eligible (CR 509.1a) and has at least one attacker in
/// [`BlockHost::attackers`] that no pair restriction or evasion `"blockedOnlyBy"` forbids
/// (CR 509.1b). Group restrictions (`"notAlone"`, `"minBlockers"`, `"maxBlockers"`) are not
/// applied to the lists; cost-gated pairs are listed (the cost may be paid). The capacity is
/// capped at the length of the list.
#[must_use]
pub fn block_options(host: &dyn BlockHost) -> BlockOptions {
    let model = Model::new(host);
    let blockers = model
        .eligible
        .iter()
        .filter_map(|&b| {
            let list = model.allowed(b);
            if list.is_empty() {
                return None;
            }
            let len = len64(list.len());
            let cap = model.capacity(b).map_or(len, |c| c.min(len));
            Some((b, list, cap))
        })
        .collect();
    BlockOptions {
        blockers,
        max_requirements: solve_max(&model),
    }
}

/// Whether `blocker` could block all of `attackers` at once by CR 509.1a and 509.1b, apart from
/// restrictions that depend on the other blocking creatures.
pub(crate) fn could_block_all(
    host: &dyn BlockHost,
    blocker: ObjectId,
    attackers: &BTreeSet<ObjectId>,
) -> bool {
    let model = Model::new(host);
    let allowed = model.allowed(blocker);
    model.eligible.contains(&blocker)
        && attackers.iter().all(|a| allowed.contains(a))
        && model
            .capacity(blocker)
            .is_none_or(|most| len64(attackers.len()) <= most)
}

/// The `DECLARE_BLOCKERS` payload of `options` (REQ-TURN-002, SRS 15.3; CR 509.1). The payload
/// has no field for [`BlockOptions::max_requirements`]; there is no damage-assignment-order
/// payload (SRS 5.2 step 4).
#[must_use]
pub fn declare_blockers_payload(options: &BlockOptions) -> ChoicePayload {
    ChoicePayload::DeclareBlockers {
        blockers: options.blockers.clone(),
    }
}

/// The maximum number of requirements that can be obeyed by a declaration that satisfies
/// CR 509.1a-b and needs no block cost (REQ-TURN-002; CR 509.1c). Exact.
#[must_use]
pub fn max_block_requirements(host: &dyn BlockHost) -> u64 {
    solve_max(&Model::new(host))
}

/// A declaration that obeys [`max_block_requirements`], satisfies CR 509.1a-b and needs no
/// block cost; empty when the maximum is 0. The same host gives the same one (R3).
#[must_use]
pub fn block_witness(host: &dyn BlockHost) -> BlockDeclaration {
    solve(&Model::new(host), true).1
}

/// The number of requirements `declaration` obeys (REQ-TURN-002; CR 509.1c): for each declared
/// eligible blocker, one per `BLOCK_REQUIREMENT` entry selecting it of which it blocks at least
/// one selected attacker, plus one per blocked attacker for each per-attacker entry selecting
/// it. Restrictions and attacker legality are not checked here.
#[must_use]
pub fn block_requirements_obeyed(host: &dyn BlockHost, declaration: &BlockDeclaration) -> u64 {
    Model::new(host).obeyed(declaration)
}

/// Checks `declaration` (REQ-TURN-002; CR 509.1a-c) and returns the number of requirements it
/// obeys.
///
/// # Errors
/// The first failure in the order: [`BlockIllegal::NotEligible`] (CR 509.1a, ascending
/// blocker), [`BlockIllegal::IllegalAttacker`] (CR 509.1a, 802.4a, ascending blocker then
/// attacker), [`BlockIllegal::OverCapacity`] (ascending blocker),
/// [`BlockIllegal::RestrictionDisobeyed`] (CR 509.1b, application order),
/// [`BlockIllegal::FewerRequirementsThanMax`] (CR 509.1c: fewer than
/// [`max_block_requirements`]; a declaration paying a block cost may obey more than it).
pub fn check_block_declaration(
    host: &dyn BlockHost,
    declaration: &BlockDeclaration,
) -> Result<u64, BlockIllegal> {
    let model = Model::new(host);
    // CR 509.1a: eligibility.
    if let Some((b, _)) = declared(declaration).find(|(b, _)| !model.eligible.contains(b)) {
        return Err(BlockIllegal::NotEligible(b));
    }
    // CR 509.1a, 802.4a: attacker legality.
    for (b, set) in declared(declaration) {
        if let Some(&a) = set.iter().find(|a| !model.attackers.contains(a)) {
            return Err(BlockIllegal::IllegalAttacker(b, a));
        }
    }
    // CR 509.1a ("one creature"), BLOCK_CAPACITY.
    for (b, set) in declared(declaration) {
        if let Some(capacity) = model.capacity(b)
            && len64(set.len()) > capacity
        {
            return Err(BlockIllegal::OverCapacity {
                blocker: b,
                capacity,
            });
        }
    }
    // CR 509.1b.
    if let Some(id) = model.disobeyed(declaration) {
        return Err(BlockIllegal::RestrictionDisobeyed(id));
    }
    // CR 509.1c.
    let obeyed = model.obeyed(declaration);
    let max = solve_max(&model);
    if obeyed < max {
        return Err(BlockIllegal::FewerRequirementsThanMax { obeyed, max });
    }
    Ok(obeyed)
}

/// The block cost items of `declaration` (REQ-TURN-002; CR 509.1d): for each applicable
/// `BLOCK_COST` entry in application order, its cost list once per selected declared blocker
/// that blocks a selected attacker (`"EACH_BLOCKER"`) or once per declared (blocker, attacker)
/// pair with both selected (`"EACH_BLOCK"`), blocker then attacker ascending.
#[must_use]
pub fn block_costs(host: &dyn BlockHost, declaration: &BlockDeclaration) -> Vec<CostAST> {
    let model = Model::new(host);
    let mut out = Vec::new();
    for &(e, per) in &model.costs {
        let Some(items) = e.modification.cost.as_ref() else {
            continue;
        };
        for (b, set) in declared(declaration) {
            if !selects_blocker(host, e, b) {
                continue;
            }
            let selected = len64(
                set.iter()
                    .filter(|&&a| selects_attacker(host, e, a))
                    .count(),
            );
            let times = match per {
                Per::EachBlocker => selected.min(1),
                Per::EachBlock => selected,
            };
            for _ in 0..times {
                out.extend(items.iter().cloned());
            }
        }
    }
    out
}

/// The locked total block cost of `items` (REQ-TURN-002; CR 509.1d): the same semantics as
/// [`total_attack_cost`](super::attack::total_attack_cost), to which it delegates.
///
/// # Errors
/// [`CostError`] if a mana item can't be resolved without a choice; [`declare_blockers`] then
/// reverses the declaration.
pub fn total_block_cost(items: &[CostAST]) -> Result<LockedCost, CostError> {
    total_attack_cost(items)
}

/// The trigger events of `declaration` (CR 509.1i, 509.3a-d).
fn block_events(declaration: &BlockDeclaration) -> BlockEvents {
    let mut events = BlockEvents::default();
    let mut becomes: BTreeSet<ObjectId> = BTreeSet::new();
    let mut blocked_by: BTreeSet<(ObjectId, ObjectId)> = BTreeSet::new();
    for (b, set) in declared(declaration) {
        events.blocks.push(b);
        for &a in set {
            events.blocks_creature.push((b, a));
            becomes.insert(a);
            blocked_by.insert((a, b));
        }
    }
    events.becomes_blocked = becomes.into_iter().collect();
    events.blocked_by = blocked_by.into_iter().collect();
    events
}

/// Declares blockers as one reversible turn-based action (REQ-TURN-002; CR 509.1, 509.1d-i,
/// 734.1).
///
/// Takes a checkpoint (innermost) on `txn`, checks the declaration (CR 509.1a-c), pays the
/// total block cost (CR 509.1d-f) through [`pay_total_cost`] with the defending player as payer
/// and the lowest-id declared blocker as its `stack_object`, then makes each declared blocker
/// still controlled by the defending player a blocking creature (CR 509.1g), marks every
/// attacker with a declared blocker blocked and every other attacker unblocked (CR 509.1h,
/// ascending, blocked ones first), and queues the block triggers once (CR 509.1i, 509.2a). No
/// partial effect survives an outcome other than [`BlockOutcome::Declared`], and no checkpoint
/// is left open. There is no damage-assignment-order prompt.
///
/// A total cost that can't be determined ([`total_block_cost`] fails) reverses the declaration
/// as [`BlockOutcome::RolledBack`] with [`PayStopReason::UnpayableCost`].
///
/// # Errors
/// [`Interrupt::Pending`] when the player must decide in the payment window (propagate it;
/// nothing has changed, the run is replay-safe), and [`Interrupt::Error`] for a protocol error.
pub fn declare_blockers<S: BlockState>(
    txn: &mut Transactions<S>,
    ctx: &mut ChoiceContext<'_>,
    declaration: &BlockDeclaration,
) -> Result<BlockOutcome, Interrupt> {
    declare_blockers_with(txn, ctx, declaration, |_, _, _, items, _| {
        Ok(total_block_cost(&items).ok())
    })
}

// CR 509.1d. The live host can ask for a payment option per
// hybrid or life symbol once all participants have been declared.
pub(crate) fn declare_blockers_with<S: BlockState>(
    txn: &mut Transactions<S>,
    ctx: &mut ChoiceContext<'_>,
    declaration: &BlockDeclaration,
    lock: super::attack::LockCombatCost,
) -> Result<BlockOutcome, Interrupt> {
    let depth = txn.depth();
    // CR 509.1, 734.1: the whole declaration is one action that can be reversed.
    let checkpoint = txn.checkpoint();
    // CR 509.1a-c.
    if let Err(illegal) = check_block_declaration(txn.state(), declaration) {
        undo(txn, checkpoint)?;
        return Ok(BlockOutcome::Illegal(illegal));
    }
    // CR 509.1d-f: total cost, locked in, mana abilities, then payment; no partial payment.
    let items = block_costs(txn.state(), declaration);
    if items.is_empty() {
        txn.commit(checkpoint).map_err(|e| {
            Interrupt::Error(ChoiceError::Procedure(format!("declare_blockers: {e}")))
        })?;
    } else {
        let player = txn.state().defending_player();
        // Non-empty: a cost needs a declared blocker.
        let Some((stack_object, _)) = declared(declaration).next() else {
            return undo(txn, checkpoint).map(BlockOutcome::RolledBack);
        };
        let locked = match lock(ctx, player, stack_object, items, "CR 509.1d") {
            Ok(Some(cost)) => cost,
            Ok(None) => return undo(txn, checkpoint).map(BlockOutcome::RolledBack),
            Err(interrupt) => {
                undo(txn, checkpoint)?;
                return Err(interrupt);
            }
        };
        match pay_attack_cost(txn, checkpoint, depth, ctx, player, stack_object, &locked)? {
            Paid::Done => {}
            // CR 509.1, 734.1: the entire declaration is reversed.
            Paid::RolledBack(r) => return Ok(BlockOutcome::RolledBack(r)),
            Paid::Cancelled(r) => return Ok(BlockOutcome::Cancelled(r)),
        }
    }
    // CR 509.1g: each chosen creature still controlled by the defending player blocks.
    let still: BTreeSet<ObjectId> = txn.state().candidates().into_iter().map(|c| c.id).collect();
    let attackers: BTreeSet<ObjectId> = txn.state().attackers().into_iter().collect();
    let state = txn.state_mut();
    // CR 702.22h: indirect blocks are consequences, not extra declared
    // blockers subject to evasion, capacity limits or additional costs.
    let expanded: BlockDeclaration = declaration
        .iter()
        .map(|(&blocker, set)| {
            (
                blocker,
                set.iter().flat_map(|&a| state.attacking_band(a)).collect(),
            )
        })
        .collect();
    let declaration = &expanded;
    for (b, set) in declared(declaration) {
        if still.contains(&b) {
            state.set_blocking(b, set);
        }
    }
    // CR 509.1h: blocked iff at least one creature was DECLARED as its blocker.
    let blocked: Vec<ObjectId> = blocker_counts(declaration).into_keys().collect();
    let unblocked: Vec<ObjectId> = attackers
        .iter()
        .copied()
        .filter(|a| !blocked.contains(a))
        .collect();
    for &a in &blocked {
        state.set_blocked(a, true);
    }
    for &a in &unblocked {
        state.set_blocked(a, false);
    }
    // CR 509.1i, 509.2a.
    let events = block_events(declaration);
    if !events.blocks.is_empty() {
        state.queue_block_triggers(&events);
    }
    Ok(BlockOutcome::Declared { blocked, unblocked })
}

/// Records a block declaration on the permanents (REQ-TURN-002; CR 509.1g-h): each declared
/// blocker's blocking set, `blocked = true` on each attacker in `attackers` with at least one
/// declared blocker and `blocked = false` on the others. `blocked` is never recomputed from the
/// blockers later, so removing every blocker from combat ([`Permanents::remove_from_combat`])
/// leaves the attacker blocked (CR 509.1h).
///
/// # Errors
/// [`PermanentError::UnknownObject`] naming the first id (declared blockers ascending with their
/// attackers, then `attackers` ascending) that is not held; nothing is changed then.
pub fn apply_blocks(
    permanents: &mut Permanents,
    attackers: &[ObjectId],
    declaration: &BlockDeclaration,
) -> Result<(), PermanentError> {
    let listed: BTreeSet<ObjectId> = attackers.iter().copied().collect();
    // Validate first so the container is unchanged on error.
    for (b, set) in declared(declaration) {
        for id in std::iter::once(b).chain(set.iter().copied()) {
            if permanents.get(id).is_none() {
                return Err(PermanentError::UnknownObject(id));
            }
        }
    }
    if let Some(&a) = listed.iter().find(|&&a| permanents.get(a).is_none()) {
        return Err(PermanentError::UnknownObject(a));
    }
    // CR 509.1g.
    for (b, set) in declared(declaration) {
        let list: Vec<ObjectId> = set.iter().copied().collect();
        permanents.set_blocking(b, &list)?;
    }
    // CR 509.1h.
    let blocked = blocker_counts(declaration);
    for a in listed {
        permanents.set_blocked(a, blocked.contains_key(&a))?;
    }
    Ok(())
}

#[cfg(test)]
mod unit_tests {
    //! Unit tests of the declare-blockers solver (REQ-TURN-002, REQ-TEST-001; CR 506.4, 506.5,
    //! 509.1, 509.3, 702.111b, 734.1, 802.4a). Synthetic creatures (plain ids), synthetic rule
    //! effects and a test host whose selectors are `{"ids": [...]}` and `{"pairs": [[b, a]]}`
    //! (R5: no card data).

    use std::collections::{BTreeMap, BTreeSet};

    use fineprint_base::hash::{Digest, leaf_digest};
    use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
    use fineprint_dsl::ability::{CostAST, RuleKind, RuleModification};
    use fineprint_dsl::expr::PlayerSelectorAST;
    use fineprint_dsl::mana::ManaCostDSL;
    use serde_json::{Value, json};

    use super::*;
    use crate::casting::{
        ManaActivation, ManaComponent, ManaPart, PayError, PayState, PayStopReason,
    };
    use crate::choice::{
        ChoiceContext, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse, ChoiceSession,
        ChoiceType, Interrupt, PendingChoiceRequest, RequestId, Status, ValidatorContract,
        ValidatorRule,
    };
    use crate::layers::{
        EffectOrigin, PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, RuleSet,
        build_rule_set,
    };
    use crate::mana::{ManaPool, ManaType, ManaUnit, PaymentMethodOffer, SpendPurpose};
    use crate::memory::SpellHistory;
    use crate::permanent::{AttackState as PermAttack, AttackTarget, Permanents};
    use crate::txn::{Transactional, Transactions};

    // -----------------------------------------------------------------------------------------
    // Fixtures
    // -----------------------------------------------------------------------------------------

    fn p(n: u64) -> PlayerId {
        PlayerId::new(n)
    }

    fn o(n: u64) -> ObjectId {
        ObjectId::new(n)
    }

    fn e(n: u64) -> EffectId {
        EffectId::new(n)
    }

    /// Two players; every player selector matches.
    struct Env;

    impl PostLayerEnvironment for Env {
        fn players(&self) -> Vec<PlayerId> {
            vec![p(1), p(2), p(3)]
        }

        fn matches_player(
            &self,
            _selector: &PlayerSelectorAST,
            _controller: PlayerId,
            _source: Option<ObjectId>,
            _candidate: PlayerId,
        ) -> bool {
            true
        }
    }

    /// One synthetic rule effect; by default it applies to player 2 (the defender).
    #[derive(Clone, Debug)]
    struct Fx {
        id: u64,
        kind: RuleKind,
        params: Vec<(String, Value)>,
        cost: Option<Vec<CostAST>>,
        players: Vec<u64>,
    }

    fn fx(id: u64, kind: RuleKind) -> Fx {
        Fx {
            id,
            kind,
            params: Vec::new(),
            cost: None,
            players: vec![2],
        }
    }

    impl Fx {
        fn with(mut self, key: &str, v: Value) -> Fx {
            self.params.push((key.to_owned(), v));
            self
        }

        fn blockers(self, ids: &[u64]) -> Fx {
            self.with("blockers", json!({ "ids": ids }))
        }

        fn attackers(self, ids: &[u64]) -> Fx {
            self.with("attackers", json!({ "ids": ids }))
        }

        fn only_by(self, pairs: &[(u64, u64)]) -> Fx {
            let list: Vec<[u64; 2]> = pairs.iter().map(|&(b, a)| [b, a]).collect();
            self.with("blockedOnlyBy", json!({ "pairs": list }))
        }

        fn cost(mut self, items: Vec<CostAST>) -> Fx {
            self.cost = Some(items);
            self
        }

        fn for_players(mut self, players: &[u64]) -> Fx {
            self.players = players.to_vec();
            self
        }
    }

    fn rules(list: &[Fx]) -> RuleSet {
        let mut reg = PostLayerEffects::new();
        for (i, f) in list.iter().enumerate() {
            let mut m = RuleModification::new(f.kind);
            for (k, v) in &f.params {
                m.params.insert(k.clone(), v.clone());
            }
            m.cost = f.cost.clone();
            reg.register_rule(
                e(f.id),
                RuleEffect {
                    source: Some(o(900)),
                    controller: p(1),
                    timestamp: Timestamp::new(u64::try_from(i).unwrap() + 1),
                    origin: EffectOrigin::Static { granted_at: None },
                    players: PlayerAffected::Fixed(f.players.iter().map(|&n| p(n)).collect()),
                    modification: m,
                },
            )
            .expect("register rule");
        }
        build_rule_set(&reg, &Env)
    }

    fn mana(text: &str) -> CostAST {
        CostAST::PayMana {
            mana: ManaCostDSL::parse(text).expect("mana cost"),
        }
    }

    fn ready(id: u64) -> BlockCandidate {
        BlockCandidate {
            id: o(id),
            tapped: false,
            is_battle: false,
        }
    }

    /// The test host: the block seam and a minimal payment state. Player 2 defends.
    #[derive(Clone, Debug)]
    struct H {
        rules: RuleSet,
        defender: PlayerId,
        cands: Vec<BlockCandidate>,
        atk: Vec<ObjectId>,
        pool: ManaPool,
        blocking: BTreeMap<ObjectId, BTreeSet<ObjectId>>,
        blocked_calls: Vec<(ObjectId, bool)>,
        triggers: Vec<BlockEvents>,
        items_unpayable: bool,
        paid: Vec<(PlayerId, ObjectId, String)>,
        lose_on_pay: Vec<ObjectId>,
        lost: BTreeSet<ObjectId>,
        cast_hooks: u32,
        /// Calls of the selector hooks, to check "only when present".
        selector_calls: std::cell::Cell<u32>,
    }

    impl H {
        /// Blockers `blockers` ready, attackers `attackers`.
        fn new(blockers: &[u64], attackers: &[u64]) -> H {
            H {
                rules: RuleSet::default(),
                defender: p(2),
                cands: blockers.iter().map(|&i| ready(i)).collect(),
                atk: attackers.iter().map(|&i| o(i)).collect(),
                pool: ManaPool::new(),
                blocking: BTreeMap::new(),
                blocked_calls: Vec::new(),
                triggers: Vec::new(),
                items_unpayable: false,
                paid: Vec::new(),
                lose_on_pay: Vec::new(),
                lost: BTreeSet::new(),
                cast_hooks: 0,
                selector_calls: std::cell::Cell::new(0),
            }
        }

        fn with_rules(mut self, list: &[Fx]) -> H {
            self.rules = rules(list);
            self
        }

        fn add_mana(&mut self, n: usize) {
            for _ in 0..n {
                self.pool.add(ManaUnit::new(ManaType::Colorless, o(500)));
            }
        }

        fn count_call(&self) {
            self.selector_calls.set(self.selector_calls.get() + 1);
        }
    }

    fn ids_of(v: Option<&Value>) -> Option<Vec<u64>> {
        v?.get("ids")?
            .as_array()?
            .iter()
            .map(Value::as_u64)
            .collect::<Option<Vec<u64>>>()
    }

    impl BlockHost for H {
        fn rule_set(&self) -> &RuleSet {
            &self.rules
        }

        fn defending_player(&self) -> PlayerId {
            self.defender
        }

        fn candidates(&self) -> Vec<BlockCandidate> {
            self.cands
                .iter()
                .filter(|c| !self.lost.contains(&c.id))
                .copied()
                .collect()
        }

        fn attackers(&self) -> Vec<ObjectId> {
            self.atk.clone()
        }

        fn blocker_matches(&self, entry: &RuleEntry, blocker: ObjectId) -> bool {
            self.count_call();
            ids_of(entry.modification.params.get("blockers"))
                .is_some_and(|ids| ids.contains(&blocker.get()))
        }

        fn attacker_matches(&self, entry: &RuleEntry, attacker: ObjectId) -> bool {
            self.count_call();
            ids_of(entry.modification.params.get("attackers"))
                .is_some_and(|ids| ids.contains(&attacker.get()))
        }

        fn pair_matches(&self, entry: &RuleEntry, blocker: ObjectId, attacker: ObjectId) -> bool {
            self.count_call();
            entry
                .modification
                .params
                .get("blockedOnlyBy")
                .and_then(|v| v.get("pairs"))
                .and_then(Value::as_array)
                .is_some_and(|list| {
                    list.iter().any(|pair| {
                        pair.as_array().is_some_and(|x| {
                            x.len() == 2
                                && x[0].as_u64() == Some(blocker.get())
                                && x[1].as_u64() == Some(attacker.get())
                        })
                    })
                })
        }
    }

    impl Transactional for H {
        fn state_hash(&self) -> Digest {
            let mut copy = self.clone();
            copy.selector_calls = std::cell::Cell::new(0);
            leaf_digest(format!("{copy:?}").as_bytes())
        }

        fn priority_player(&self) -> Option<PlayerId> {
            Some(p(1))
        }

        fn carry_durable(restored: H, _before: &H, _after: &H) -> H {
            restored
        }
    }

    impl PayState for H {
        fn mana_pool(&self, _player: PlayerId) -> &ManaPool {
            &self.pool
        }

        fn mana_pool_mut(&mut self, _player: PlayerId) -> &mut ManaPool {
            &mut self.pool
        }

        fn available_mana_abilities(&self, _player: PlayerId) -> Vec<(ObjectId, String)> {
            Vec::new()
        }

        fn activate_mana_ability(
            &mut self,
            _player: PlayerId,
            _source: ObjectId,
            _ability_id: &str,
        ) -> Result<ManaActivation, PayError> {
            Err(PayError::Illegal("none".to_owned()))
        }

        fn cost_is_late(&self, _player: PlayerId, _item: &CostAST) -> bool {
            false
        }

        fn pay_cost_item(
            &mut self,
            player: PlayerId,
            stack_object: ObjectId,
            item: &CostAST,
        ) -> Result<ManaActivation, PayError> {
            if self.items_unpayable {
                return Err(PayError::Unpayable);
            }
            self.paid
                .push((player, stack_object, item.name().to_owned()));
            for c in std::mem::take(&mut self.lose_on_pay) {
                self.lost.insert(c);
            }
            Ok(ManaActivation::default())
        }

        fn pay_life(&mut self, _player: PlayerId, _amount: u64) -> Result<(), PayError> {
            Err(PayError::Unpayable)
        }

        fn payment_methods(
            &self,
            _player: PlayerId,
            _stack_object: ObjectId,
            _cost: &LockedCost,
        ) -> Vec<PaymentMethodOffer> {
            Vec::new()
        }

        fn apply_payment_method(
            &mut self,
            _player: PlayerId,
            _stack_object: ObjectId,
            _offer: &PaymentMethodOffer,
            _objects: &[ObjectId],
            _remaining: &ManaComponent,
        ) -> Result<ManaComponent, PayError> {
            Err(PayError::Unpayable)
        }

        fn record_cast(&mut self, _player: PlayerId, _stack_object: ObjectId, _h: SpellHistory) {
            self.cast_hooks += 1;
        }

        fn queue_cast_triggers(&mut self, _player: PlayerId, _stack_object: ObjectId) {
            self.cast_hooks += 1;
        }

        fn purpose(&self, _player: PlayerId, _stack_object: ObjectId) -> SpendPurpose {
            SpendPurpose::new(["block"])
        }
    }

    impl BlockState for H {
        fn set_blocking(&mut self, blocker: ObjectId, attackers: &BTreeSet<ObjectId>) {
            self.blocking.insert(blocker, attackers.clone());
        }

        fn set_blocked(&mut self, attacker: ObjectId, blocked: bool) {
            self.blocked_calls.push((attacker, blocked));
        }

        fn queue_block_triggers(&mut self, events: &BlockEvents) {
            self.triggers.push(events.clone());
        }
    }

    fn decl(pairs: &[(u64, &[u64])]) -> BlockDeclaration {
        pairs
            .iter()
            .map(|&(b, atk)| (o(b), atk.iter().map(|&a| o(a)).collect()))
            .collect()
    }

    fn check(h: &H, pairs: &[(u64, &[u64])]) -> Result<u64, BlockIllegal> {
        check_block_declaration(h, &decl(pairs))
    }

    fn listed(h: &H) -> Vec<(u64, Vec<u64>, u64)> {
        block_options(h)
            .blockers
            .into_iter()
            .map(|(b, l, c)| (b.get(), l.into_iter().map(ObjectId::get).collect(), c))
            .collect()
    }

    /// Runs `declare_blockers` with the auto-default test context; checks no checkpoint is open.
    fn run(h: H, d: &BlockDeclaration) -> (H, Result<BlockOutcome, Interrupt>) {
        let mut txn = Transactions::new(h);
        let mut ctx = ChoiceContext::auto_default();
        let out = declare_blockers(&mut txn, &mut ctx, d);
        assert_eq!(txn.depth(), 0, "a checkpoint was left open");
        (txn.into_state().expect("closed"), out)
    }

    fn ids(v: &[u64]) -> Vec<ObjectId> {
        v.iter().map(|&i| o(i)).collect()
    }

    // -----------------------------------------------------------------------------------------
    // Eligibility, attackers, capacity (CR 509.1a, 802.4a)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_eligibility_509_1a() {
        // REQ-TURN-002; CR 509.1a: untapped, not a battle, a candidate; duplicates merged
        // conservatively.
        let mut h = H::new(&[1, 2, 3, 4], &[11]);
        h.cands[1].tapped = true;
        h.cands[2].is_battle = true;
        h.cands.push(BlockCandidate {
            tapped: true,
            ..ready(4)
        });
        h.cands.push(ready(1));
        assert_eq!(listed(&h), vec![(1, vec![11], 1)]);
        assert_eq!(
            check(&h, &[(2, &[11])]),
            Err(BlockIllegal::NotEligible(o(2)))
        );
        assert_eq!(
            check(&h, &[(3, &[11])]),
            Err(BlockIllegal::NotEligible(o(3)))
        );
        assert_eq!(
            check(&h, &[(4, &[11])]),
            Err(BlockIllegal::NotEligible(o(4)))
        );
        assert_eq!(
            check(&h, &[(5, &[11])]),
            Err(BlockIllegal::NotEligible(o(5)))
        );
        assert_eq!(check(&h, &[(1, &[11])]), Ok(0));
        // Ascending blocker: the lowest ineligible one is reported first.
        assert_eq!(
            check(&h, &[(3, &[11]), (2, &[11])]),
            Err(BlockIllegal::NotEligible(o(2)))
        );
        // An empty set means "not blocking" and is ignored.
        assert_eq!(check(&h, &[(5, &[]), (1, &[11])]), Ok(0));
    }

    #[test]
    fn req_turn_002_attacker_legality_509_1a_802_4a() {
        // REQ-TURN-002; CR 509.1a, 802.4a: only the attackers the host lists may be blocked;
        // eligibility is reported before attacker legality.
        let h = H::new(&[1, 2], &[11, 12]);
        assert_eq!(
            check(&h, &[(1, &[13])]),
            Err(BlockIllegal::IllegalAttacker(o(1), o(13)))
        );
        assert_eq!(
            check(&h, &[(2, &[14]), (1, &[11])]),
            Err(BlockIllegal::IllegalAttacker(o(2), o(14)))
        );
        assert_eq!(
            check(&h, &[(3, &[13])]),
            Err(BlockIllegal::NotEligible(o(3)))
        );
        // No attackers: nobody is listed.
        assert!(block_options(&H::new(&[1], &[])).blockers.is_empty());
    }

    #[test]
    fn req_turn_002_capacity_default_one() {
        // REQ-TURN-002; CR 509.1a ("one creature"): default capacity 1, reported after attacker
        // legality.
        let h = H::new(&[1, 2], &[11, 12]);
        assert_eq!(
            check(&h, &[(2, &[11, 12]), (1, &[11, 12])]),
            Err(BlockIllegal::OverCapacity {
                blocker: o(1),
                capacity: 1
            })
        );
        assert_eq!(
            check(&h, &[(1, &[11, 13])]),
            Err(BlockIllegal::IllegalAttacker(o(1), o(13)))
        );
        assert_eq!(listed(&h), vec![(1, vec![11, 12], 1), (2, vec![11, 12], 1)]);
    }

    #[test]
    fn req_turn_002_capacity_params() {
        // REQ-TURN-002; CR 509.1a; BLOCK_CAPACITY "additional", "max", "UNBOUNDED", the greater
        // of the sum and the largest max; malformed entries ignored.
        let atk = [11, 12, 13, 14, 15];
        let h = H::new(&[1, 2, 3, 4, 5, 6], &atk).with_rules(&[
            fx(1, RuleKind::BlockCapacity)
                .blockers(&[1, 2])
                .with("additional", json!(1)),
            fx(2, RuleKind::BlockCapacity)
                .blockers(&[2])
                .with("additional", json!(1)),
            fx(3, RuleKind::BlockCapacity)
                .blockers(&[2, 3])
                .with("max", json!(2)),
            fx(4, RuleKind::BlockCapacity)
                .blockers(&[4])
                .with("max", json!("UNBOUNDED")),
            fx(5, RuleKind::BlockCapacity)
                .blockers(&[5])
                .with("max", json!("lots")),
            fx(6, RuleKind::BlockCapacity)
                .blockers(&[5])
                .with("max", json!(4))
                .with("additional", json!(-1)),
            fx(7, RuleKind::BlockCapacity)
                .blockers(&[6])
                .with("max", json!(4))
                .with("additional", json!(1)),
            // Not applying to the defender.
            fx(8, RuleKind::BlockCapacity)
                .for_players(&[1])
                .with("max", json!("UNBOUNDED")),
        ]);
        let caps: Vec<(u64, u64)> = listed(&h).into_iter().map(|(b, _, c)| (b, c)).collect();
        assert_eq!(caps, vec![(1, 2), (2, 3), (3, 2), (4, 5), (5, 1), (6, 4)]);
        assert_eq!(
            check(&h, &[(2, &[11, 12, 13, 14])]),
            Err(BlockIllegal::OverCapacity {
                blocker: o(2),
                capacity: 3
            })
        );
        assert_eq!(check(&h, &[(4, &atk)]), Ok(0));
        assert_eq!(
            check(&h, &[(5, &[11, 12])]),
            Err(BlockIllegal::OverCapacity {
                blocker: o(5),
                capacity: 1
            })
        );
        // Unbounded beats every integer.
        let h = H::new(&[1], &[11, 12, 13]).with_rules(&[
            fx(1, RuleKind::BlockCapacity).with("max", json!(1)),
            fx(2, RuleKind::BlockCapacity).with("max", json!("UNBOUNDED")),
        ]);
        assert_eq!(listed(&h), vec![(1, vec![11, 12, 13], 3)]);
    }

    // -----------------------------------------------------------------------------------------
    // Restrictions (CR 509.1b, 506.5)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_pair_restriction() {
        // REQ-TURN-002; CR 509.1b: "the selected blockers can't block the selected attackers";
        // absent selectors select everything without calling the host; "rule" is unknown.
        let h = H::new(&[1, 2], &[11, 12]).with_rules(&[
            fx(1, RuleKind::BlockRestriction)
                .blockers(&[1])
                .attackers(&[11])
                .with("rule", json!("CANT_BLOCK")),
            fx(2, RuleKind::BlockRestriction).blockers(&[2]),
        ]);
        assert_eq!(listed(&h), vec![(1, vec![12], 1)]);
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(1)))
        );
        assert_eq!(
            check(&h, &[(2, &[12])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(2)))
        );
        assert_eq!(check(&h, &[(1, &[12])]), Ok(0));
        // No selector at all: the host is never asked.
        let h = H::new(&[1], &[11]).with_rules(&[fx(1, RuleKind::BlockRestriction)]);
        assert!(listed(&h).is_empty());
        assert_eq!(h.selector_calls.get(), 0);
    }

    #[test]
    fn req_turn_002_not_alone_506_5() {
        // REQ-TURN-002; CR 506.5, 509.1b: a selected blocker can't block alone; "attackers" is
        // ignored in this form; a "notAlone" that is not true makes the entry ignored.
        let h = H::new(&[1, 2], &[11, 12]).with_rules(&[fx(1, RuleKind::BlockRestriction)
            .blockers(&[1])
            .attackers(&[99])
            .with("notAlone", json!(true))]);
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(1)))
        );
        assert_eq!(check(&h, &[(1, &[11]), (2, &[12])]), Ok(0));
        assert_eq!(check(&h, &[(2, &[12])]), Ok(0));
        // Group restrictions are not applied to the option lists.
        assert_eq!(listed(&h), vec![(1, vec![11, 12], 1), (2, vec![11, 12], 1)]);
        for bad in [json!(false), json!("true"), json!(1)] {
            let h = H::new(&[1], &[11])
                .with_rules(&[fx(1, RuleKind::BlockRestriction).with("notAlone", bad)]);
            assert_eq!(check(&h, &[(1, &[11])]), Ok(0));
        }
    }

    #[test]
    fn req_turn_002_evasion_blocked_only_by() {
        // REQ-TURN-002; CR 509.1b, 702.9b (shape only): a pair with a selected attacker is
        // allowed only if "blockedOnlyBy" selects it; unselected attackers are free; EVASION
        // binds only the defending players that it lists.
        let h = H::new(&[1, 2], &[11, 12]).with_rules(&[fx(1, RuleKind::Evasion)
            .attackers(&[11])
            .only_by(&[(2, 11)])]);
        assert_eq!(listed(&h), vec![(1, vec![12], 1), (2, vec![11, 12], 1)]);
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(1)))
        );
        assert_eq!(check(&h, &[(2, &[11]), (1, &[12])]), Ok(0));
        let other = H::new(&[1, 2], &[11, 12]).with_rules(&[fx(1, RuleKind::Evasion)
            .attackers(&[11])
            .only_by(&[(2, 11)])
            .for_players(&[1])]);
        assert_eq!(check(&other, &[(1, &[11])]), Ok(0));
        // No "blockedOnlyBy": every pair is allowed.
        let h = H::new(&[1], &[11]).with_rules(&[fx(1, RuleKind::Evasion).attackers(&[11])]);
        assert_eq!(check(&h, &[(1, &[11])]), Ok(0));
        // An unreadable selector selects nothing (R12).
        let h = H::new(&[1], &[11])
            .with_rules(&[fx(1, RuleKind::Evasion).with("blockedOnlyBy", json!("???"))]);
        assert!(listed(&h).is_empty());
    }

    #[test]
    fn req_turn_002_evasion_cumulative_509_1b() {
        // REQ-TURN-002; CR 509.1b ("Different evasion abilities are cumulative"): two evasion
        // entries on one attacker; a blocker must satisfy both.
        let h = H::new(&[1, 2, 3], &[11]).with_rules(&[
            fx(1, RuleKind::Evasion).only_by(&[(1, 11), (2, 11)]),
            fx(2, RuleKind::Evasion).only_by(&[(2, 11), (3, 11)]),
        ]);
        assert_eq!(listed(&h), vec![(2, vec![11], 1)]);
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(2)))
        );
        assert_eq!(
            check(&h, &[(3, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(1)))
        );
        assert_eq!(check(&h, &[(2, &[11])]), Ok(0));
    }

    #[test]
    fn req_turn_002_menace_min_blockers_702_111b() {
        // REQ-TURN-002, REQ-TEST-001; CR 702.111b, 509.1b: minBlockers 2; zero blockers is
        // fine; maxBlockers 1; malformed bounds make the entry ignored.
        let h = H::new(&[1, 2, 3], &[11, 12]).with_rules(&[fx(1, RuleKind::Evasion)
            .attackers(&[11])
            .with("minBlockers", json!(2))]);
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(1)))
        );
        assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(0));
        assert_eq!(check(&h, &[(1, &[12])]), Ok(0));
        assert_eq!(check(&h, &[]), Ok(0));
        // Not applied to the lists.
        assert_eq!(listed(&h).len(), 3);
        let h = H::new(&[1, 2], &[11])
            .with_rules(&[fx(1, RuleKind::Evasion).with("maxBlockers", json!(1))]);
        assert_eq!(
            check(&h, &[(1, &[11]), (2, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(1)))
        );
        assert_eq!(check(&h, &[(2, &[11])]), Ok(0));
        for bad in [json!(-2), json!("2"), json!(2.5), json!(null)] {
            let h = H::new(&[1], &[11]).with_rules(&[
                fx(1, RuleKind::Evasion).with("minBlockers", bad.clone()),
                fx(2, RuleKind::Evasion)
                    .with("maxBlockers", bad)
                    .only_by(&[]),
            ]);
            assert_eq!(check(&h, &[(1, &[11])]), Ok(0), "ignored entirely");
        }
    }

    #[test]
    fn req_turn_002_restrictions_in_application_order_across_kinds() {
        // REQ-TURN-002; CR 509.1b: BLOCK_RESTRICTION and EVASION are checked together in
        // application order.
        let h = H::new(&[1], &[11]).with_rules(&[
            fx(5, RuleKind::Evasion).with("maxBlockers", json!(0)),
            fx(3, RuleKind::BlockRestriction),
        ]);
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(5)))
        );
        let h = H::new(&[1], &[11]).with_rules(&[
            fx(3, RuleKind::BlockRestriction),
            fx(5, RuleKind::Evasion).with("maxBlockers", json!(0)),
        ]);
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(3)))
        );
        // Capacity is reported before restrictions.
        assert_eq!(
            check(
                &H::new(&[1], &[11, 12]).with_rules(&[fx(3, RuleKind::BlockRestriction)]),
                &[(1, &[11, 12])]
            ),
            Err(BlockIllegal::OverCapacity {
                blocker: o(1),
                capacity: 1
            })
        );
    }

    // -----------------------------------------------------------------------------------------
    // Requirements and the maximum (CR 509.1c)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_requirement_basic() {
        // REQ-TURN-002; CR 509.1c: "blocks if able"; one requirement per selected eligible
        // blocker; duplicates count separately; obeyed only by a block.
        let h = H::new(&[1, 2], &[11]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).blockers(&[1]),
            fx(2, RuleKind::BlockRequirement).blockers(&[1]),
        ]);
        assert_eq!(max_block_requirements(&h), 2);
        assert_eq!(block_options(&h).max_requirements, 2);
        assert_eq!(check(&h, &[(1, &[11])]), Ok(2));
        assert_eq!(
            check(&h, &[(2, &[11])]),
            Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 2 })
        );
        assert_eq!(block_requirements_obeyed(&h, &decl(&[(1, &[11])])), 2);
        assert_eq!(block_requirements_obeyed(&h, &decl(&[(1, &[])])), 0);
        // A tapped blocker has no requirement.
        let mut h = h;
        h.cands[0].tapped = true;
        assert_eq!(max_block_requirements(&h), 0);
        assert_eq!(check(&h, &[]), Ok(0));
    }

    #[test]
    fn req_turn_002_menace_example_509_1c() {
        // REQ-TURN-002, REQ-TEST-001 ("menace with requirements"); CR 509.1c example: creature
        // 1 blocks if able, creature 2 has no abilities, attacker 11 has menace. Both must block.
        let h = H::new(&[1, 2], &[11]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).blockers(&[1]),
            fx(2, RuleKind::Evasion)
                .attackers(&[11])
                .with("minBlockers", json!(2)),
        ]);
        assert_eq!(max_block_requirements(&h), 1);
        assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(1));
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(2)))
        );
        assert_eq!(
            check(&h, &[(2, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(2)))
        );
        assert_eq!(
            check(&h, &[]),
            Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
        );
        // With a third creature that can't block, the menace attacker can't be blocked with
        // only one able creature: the maximum is 0.
        let h = H::new(&[1], &[11]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).blockers(&[1]),
            fx(2, RuleKind::Evasion).with("minBlockers", json!(2)),
        ]);
        assert_eq!(max_block_requirements(&h), 0);
        assert_eq!(check(&h, &[]), Ok(0));
    }

    #[test]
    fn req_turn_002_one_blocker_per_attacker() {
        // CR 509.1b-c. Duplicate requirements count separately, but surplus
        // blockers cannot score twice or compensate for ignoring an attacker.
        let first = fx(1, RuleKind::BlockRequirement)
            .attackers(&[11, 12])
            .with("perAttacker", json!(true));
        let h = H::new(&[1, 2, 3], &[11, 12, 13]).with_rules(&[
            first,
            fx(2, RuleKind::BlockRequirement)
                .attackers(&[11])
                .with("perAttacker", json!(true)),
            fx(3, RuleKind::Evasion)
                .attackers(&[12])
                .with("minBlockers", json!(2)),
        ]);
        assert_eq!(max_block_requirements(&h), 3);
        assert_eq!(check(&h, &[(1, &[11]), (2, &[12]), (3, &[12])]), Ok(3));
        assert_eq!(
            check(&h, &[(1, &[11]), (2, &[11]), (3, &[13])]),
            Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 2, max: 3 })
        );
        let h = H::new(&[1, 2], &[11, 12]).with_rules(&[
            fx(1, RuleKind::BlockRequirement)
                .attackers(&[11])
                .with("perAttacker", json!(true)),
            fx(2, RuleKind::BlockRequirement)
                .blockers(&[2])
                .attackers(&[12]),
        ]);
        assert_eq!(check(&h, &[(1, &[11]), (2, &[12])]), Ok(2));
        let h = H::new(&[1, 2], &[11]).with_rules(&[fx(1, RuleKind::BlockRequirement)
            .attackers(&[11])
            .with("perAttacker", json!(true))]);
        assert_eq!(check(&h, &[(1, &[11])]), Ok(1));
        assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(1));
    }

    /// REQ-TURN-002. CR 509.1c. "Must be blocked by one of these if able" is one requirement.
    #[test]
    fn req_turn_002_blocked_by_one_of_a_quality() {
        let h = H::new(&[1, 2, 3], &[11, 12]).with_rules(&[fx(1, RuleKind::BlockRequirement)
            .blockers(&[1, 2])
            .attackers(&[11])
            .with("perAttacker", json!(true))]);
        assert_eq!(max_block_requirements(&h), 1);
        assert_eq!(check(&h, &[(1, &[11])]), Ok(1));
        assert_eq!(check(&h, &[(1, &[12]), (2, &[11])]), Ok(1));
        assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(1));
        assert_eq!(
            check(&h, &[(1, &[12]), (3, &[11])]),
            Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
        );
        let h = H::new(&[3], &[11]).with_rules(&[fx(1, RuleKind::BlockRequirement)
            .blockers(&[1])
            .attackers(&[11])
            .with("perAttacker", json!(true))]);
        assert_eq!(check(&h, &[]), Ok(0));
    }

    #[test]
    fn req_turn_002_must_be_blocked_if_able() {
        // REQ-TURN-002; CR 509.1c: "must be blocked if able" is a requirement on each able
        // blocker with an "attackers" selector (modelling decision).
        let h = H::new(&[1, 2, 3], &[11, 12]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).attackers(&[11]),
            fx(2, RuleKind::BlockRestriction)
                .blockers(&[3])
                .attackers(&[11]),
        ]);
        assert_eq!(max_block_requirements(&h), 2);
        assert_eq!(check(&h, &[(1, &[11]), (2, &[11]), (3, &[12])]), Ok(2));
        assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(2));
        assert_eq!(
            check(&h, &[(1, &[11]), (2, &[12])]),
            Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 1, max: 2 })
        );
        // With capacity, blocking 11 and 12 obeys it too.
        let h = H::new(&[1], &[11, 12]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).attackers(&[11]),
            fx(2, RuleKind::BlockCapacity).with("additional", json!(1)),
        ]);
        assert_eq!(check(&h, &[(1, &[11, 12])]), Ok(1));
        assert_eq!(
            check(&h, &[(1, &[12])]),
            Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 })
        );
    }

    #[test]
    fn req_turn_002_max_blockers_limits_requirements() {
        // REQ-TURN-002; CR 509.1c: three creatures must block, the only attacker can't be
        // blocked by more than one creature: the maximum is 1, not 3.
        let h = H::new(&[1, 2, 3], &[11]).with_rules(&[
            fx(1, RuleKind::BlockRequirement),
            fx(2, RuleKind::Evasion).with("maxBlockers", json!(1)),
        ]);
        assert_eq!(max_block_requirements(&h), 1);
        assert_eq!(check(&h, &[(2, &[11])]), Ok(1));
        // Not alone: two creatures that can't block alone and one attacker with menace.
        let h = H::new(&[1, 2], &[11]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).blockers(&[1]),
            fx(2, RuleKind::BlockRestriction)
                .blockers(&[1])
                .with("notAlone", json!(true)),
        ]);
        assert_eq!(max_block_requirements(&h), 1);
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::RestrictionDisobeyed(e(2)))
        );
        assert_eq!(check(&h, &[(1, &[11]), (2, &[11])]), Ok(1));
    }

    #[test]
    fn req_turn_002_cost_gated_requirement_not_obligatory() {
        // REQ-TURN-002; CR 509.1c ("that player is not required to pay that cost"): the
        // maximum ignores cost-gated blocks; paying may obey more than the maximum.
        let h = H::new(&[1], &[11, 12]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).blockers(&[1]),
            fx(2, RuleKind::BlockCost)
                .attackers(&[11])
                .cost(vec![mana("{1}")]),
        ]);
        assert_eq!(max_block_requirements(&h), 1);
        assert_eq!(check(&h, &[(1, &[12])]), Ok(1));
        assert_eq!(check(&h, &[(1, &[11])]), Ok(1));
        // Only the gated attacker: the requirement is not obligatory.
        let h = H::new(&[1], &[11]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).blockers(&[1]),
            fx(2, RuleKind::BlockCost).cost(vec![mana("{1}")]),
        ]);
        assert_eq!(max_block_requirements(&h), 0);
        assert_eq!(check(&h, &[]), Ok(0));
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Ok(1),
            "paying obeys more than the max"
        );
        // Cost-gated pairs are still listed.
        assert_eq!(listed(&h), vec![(1, vec![11], 1)]);
    }

    #[test]
    fn req_turn_002_requirement_not_applying_to_defender_ignored() {
        // REQ-TURN-002; CR 509.1c: BLOCK_* kinds are read for the defending player only.
        let h = H::new(&[1], &[11]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).for_players(&[1]),
            fx(2, RuleKind::BlockRestriction).for_players(&[3]),
        ]);
        assert_eq!(max_block_requirements(&h), 0);
        assert_eq!(check(&h, &[(1, &[11])]), Ok(0));
    }

    #[test]
    fn req_turn_002_requirement_profiles_capacity() {
        // REQ-TURN-002; CR 509.1c: one blocker of capacity 2 with requirements on different
        // attackers obeys both by blocking two of them.
        let h = H::new(&[1], &[11, 12, 13]).with_rules(&[
            fx(1, RuleKind::BlockRequirement).attackers(&[11]),
            fx(2, RuleKind::BlockRequirement).attackers(&[12]),
            fx(3, RuleKind::BlockRequirement).attackers(&[13]),
            fx(4, RuleKind::BlockCapacity).with("max", json!(2)),
        ]);
        assert_eq!(max_block_requirements(&h), 2);
        assert_eq!(check(&h, &[(1, &[11, 13])]), Ok(2));
        assert_eq!(
            check(&h, &[(1, &[11])]),
            Err(BlockIllegal::FewerRequirementsThanMax { obeyed: 1, max: 2 })
        );
    }

    #[test]
    fn req_turn_002_large_board_exact() {
        // REQ-TURN-002; CR 509.1c, 702.111b: 30 blockers that each block if able, 6 menace
        // attackers capped at 3 blockers each: 18 blockers can block menace attackers, the
        // other 12 block the 4 plain attackers.
        let blockers: Vec<u64> = (1..=30).collect();
        let atk: Vec<u64> = (101..=110).collect();
        let h = H::new(&blockers, &atk).with_rules(&[
            fx(1, RuleKind::BlockRequirement),
            fx(2, RuleKind::Evasion)
                .attackers(&[101, 102, 103, 104, 105, 106])
                .with("minBlockers", json!(2))
                .with("maxBlockers", json!(3)),
            fx(3, RuleKind::BlockRestriction)
                .blockers(&[30])
                .with("notAlone", json!(true)),
        ]);
        assert_eq!(max_block_requirements(&h), 30);
        let h = H::new(&blockers, &atk[..6]).with_rules(&[
            fx(1, RuleKind::BlockRequirement),
            fx(2, RuleKind::Evasion)
                .with("minBlockers", json!(2))
                .with("maxBlockers", json!(3)),
        ]);
        assert_eq!(max_block_requirements(&h), 18);
    }

    // -----------------------------------------------------------------------------------------
    // Costs (CR 509.1d)
    // -----------------------------------------------------------------------------------------

    fn locked_generic(items: &[CostAST]) -> u64 {
        match total_block_cost(items).expect("lockable").mana() {
            ManaPart::Payable(m) => m.generic,
            ManaPart::Unpayable => panic!("unpayable"),
        }
    }

    #[test]
    fn req_turn_002_block_costs_per_modes() {
        // REQ-TURN-002; CR 509.1d: EACH_BLOCKER (default and unknown values) once per selected
        // blocker blocking a selected attacker; EACH_BLOCK once per pair; application order,
        // then blocker and attacker ascending; an entry without a cost list does nothing.
        let mut caps = fx(9, RuleKind::BlockCapacity).with("max", json!("UNBOUNDED"));
        caps.id = 9;
        let h = H::new(&[1, 2, 3], &[11, 12, 13]).with_rules(&[
            fx(1, RuleKind::BlockCost)
                .attackers(&[11, 12])
                .cost(vec![mana("{1}")]),
            fx(2, RuleKind::BlockCost)
                .with("per", json!("EACH_BLOCK"))
                .blockers(&[2, 3])
                .cost(vec![CostAST::TapSource]),
            fx(3, RuleKind::BlockCost)
                .with("per", json!("SOMETHING"))
                .blockers(&[3])
                .cost(vec![CostAST::UntapSource]),
            fx(4, RuleKind::BlockCost).with("per", json!("EACH_BLOCK")),
            fx(5, RuleKind::BlockCost).cost(Vec::new()),
            caps,
        ]);
        let d = decl(&[(3, &[13]), (2, &[11, 12, 13]), (1, &[11, 12])]);
        assert_eq!(
            block_costs(&h, &d),
            vec![
                mana("{1}"),
                mana("{1}"),
                CostAST::TapSource,
                CostAST::TapSource,
                CostAST::TapSource,
                CostAST::TapSource,
                CostAST::UntapSource,
            ]
        );
        assert!(block_costs(&h, &decl(&[])).is_empty());
        assert!(block_costs(&h, &decl(&[(1, &[])])).is_empty());
        assert_eq!(locked_generic(&block_costs(&h, &d)), 2);
    }

    #[test]
    fn req_turn_002_total_block_cost_delegates() {
        // REQ-TURN-002; CR 509.1d: identical to total_attack_cost; {X} can't be locked.
        let items = vec![mana("{2}"), CostAST::TapSource, mana("{1}")];
        assert_eq!(total_block_cost(&items), total_attack_cost(&items));
        assert_eq!(locked_generic(&items), 3);
        assert!(total_block_cost(&[mana("{X}")]).is_err());
        assert!(total_block_cost(&[]).is_ok());
    }

    // -----------------------------------------------------------------------------------------
    // declare_blockers (CR 509.1d-i, 734.1)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_declare_division_among_blockers_no_order_prompt() {
        // REQ-TURN-002, REQ-TEST-001 ("division among multiple blockers with no
        // damage-assignment-order prompt"); CR 509.1g-i: two blockers on one attacker, a third
        // attacker unblocked. The run completes without any choice request.
        let h = H::new(&[1, 2, 3], &[11, 12, 13]);
        let d = decl(&[(2, &[11]), (1, &[11]), (3, &[12]), (4, &[])]);
        let procedure = move |s: &mut H, ctx: &mut ChoiceContext<'_>| {
            let mut txn = Transactions::new(s.clone());
            let out = declare_blockers(&mut txn, ctx, &d)?;
            *s = txn.into_state().expect("closed");
            Ok(out)
        };
        let session = ChoiceSession::start(h, procedure).expect("start");
        assert!(session.pending().is_none(), "no prompt of any kind");
        let Status::Done { state, output } = session.status() else {
            panic!("pending");
        };
        assert_eq!(
            output,
            &BlockOutcome::Declared {
                blocked: ids(&[11, 12]),
                unblocked: ids(&[13])
            }
        );
        assert_eq!(state.blocking, decl(&[(1, &[11]), (2, &[11]), (3, &[12])]));
        assert_eq!(
            state.blocked_calls,
            vec![(o(11), true), (o(12), true), (o(13), false)]
        );
        assert_eq!(
            state.triggers,
            vec![BlockEvents {
                blocks: ids(&[1, 2, 3]),
                blocks_creature: vec![(o(1), o(11)), (o(2), o(11)), (o(3), o(12))],
                becomes_blocked: ids(&[11, 12]),
                blocked_by: vec![(o(11), o(1)), (o(11), o(2)), (o(12), o(3))],
            }]
        );
    }

    #[test]
    fn req_turn_002_declare_multi_block_events() {
        // REQ-TURN-002; CR 509.3a-d: one blocker blocking two attackers: one "blocks" event,
        // two "blocks a creature" events.
        let h = H::new(&[1], &[11, 12])
            .with_rules(&[fx(1, RuleKind::BlockCapacity).with("additional", json!(1))]);
        let (h, out) = run(h, &decl(&[(1, &[12, 11])]));
        assert_eq!(
            out,
            Ok(BlockOutcome::Declared {
                blocked: ids(&[11, 12]),
                unblocked: vec![]
            })
        );
        assert_eq!(
            h.triggers,
            vec![BlockEvents {
                blocks: ids(&[1]),
                blocks_creature: vec![(o(1), o(11)), (o(1), o(12))],
                becomes_blocked: ids(&[11, 12]),
                blocked_by: vec![(o(11), o(1)), (o(12), o(1))],
            }]
        );
    }

    #[test]
    fn req_turn_002_declare_empty() {
        // REQ-TURN-002; CR 509.1h: no blockers: every attacker unblocked, nothing triggers.
        let (h, out) = run(H::new(&[1], &[12, 11]), &decl(&[(1, &[])]));
        assert_eq!(
            out,
            Ok(BlockOutcome::Declared {
                blocked: vec![],
                unblocked: ids(&[11, 12])
            })
        );
        assert!(h.triggers.is_empty());
        assert!(h.blocking.is_empty());
        assert_eq!(h.blocked_calls, vec![(o(11), false), (o(12), false)]);
    }

    #[test]
    fn req_turn_002_declare_illegal_changes_nothing() {
        // REQ-TURN-002; CR 509.1, 734.1.
        let h = H::new(&[1], &[11]).with_rules(&[fx(1, RuleKind::BlockRequirement)]);
        let before = h.state_hash();
        let (after, out) = run(h, &decl(&[]));
        assert_eq!(
            out,
            Ok(BlockOutcome::Illegal(
                BlockIllegal::FewerRequirementsThanMax { obeyed: 0, max: 1 }
            ))
        );
        assert_eq!(after.state_hash(), before);
    }

    fn taxed(blockers: &[u64], attackers: &[u64]) -> H {
        H::new(blockers, attackers)
            .with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![mana("{2}")])])
    }

    #[test]
    fn req_turn_002_declare_payable_cost() {
        // REQ-TURN-002; CR 509.1d-g: {2} per blocker paid from the defender's pool; no cast
        // hook is called.
        let mut h = taxed(&[1, 2], &[11]);
        h.add_mana(4);
        let (h, out) = run(h, &decl(&[(1, &[11]), (2, &[11])]));
        assert_eq!(
            out,
            Ok(BlockOutcome::Declared {
                blocked: ids(&[11]),
                unblocked: vec![]
            })
        );
        assert_eq!(h.pool.units().len(), 0);
        assert_eq!(h.cast_hooks, 0);
        assert_eq!(h.blocking.len(), 2);
        assert_eq!(h.triggers.len(), 1);
    }

    #[test]
    fn req_turn_002_declare_cost_payer_and_stack_object() {
        // REQ-TURN-002; CR 509.1d-f: the defending player pays; the stack object is the lowest
        // declared blocker.
        let h = H::new(&[3, 5], &[11]).with_rules(&[fx(1, RuleKind::BlockCost)
            .blockers(&[5])
            .cost(vec![CostAST::TapSource])]);
        let (h, out) = run(h, &decl(&[(5, &[11]), (3, &[11]), (1, &[])]));
        assert!(matches!(out, Ok(BlockOutcome::Declared { .. })));
        assert_eq!(h.paid, vec![(p(2), o(3), "TAP_SOURCE".to_owned())]);
    }

    #[test]
    fn req_turn_002_declare_unpayable_rolls_back() {
        // REQ-TURN-002; CR 509.1, 734.1: an unpayable cost reverses the whole declaration.
        let mut h = H::new(&[1], &[11])
            .with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![CostAST::TapSource])]);
        h.items_unpayable = true;
        let before = h.state_hash();
        let (after, out) = run(h, &decl(&[(1, &[11])]));
        match out {
            Ok(BlockOutcome::RolledBack(r)) => assert_eq!(r.state_hash, before),
            other => panic!("expected RolledBack, got {other:?}"),
        }
        assert!(after.blocking.is_empty() && after.blocked_calls.is_empty());
        assert!(after.triggers.is_empty());
        assert_eq!(after.state_hash(), before);
    }

    #[test]
    fn req_turn_002_declare_cancelled() {
        // REQ-TURN-002; CR 734.1: the auto-default answer of an unpayable mana window cancels;
        // everything is reversed.
        let h = taxed(&[1], &[11]);
        let before = h.state_hash();
        let (after, out) = run(h, &decl(&[(1, &[11])]));
        match out {
            Ok(BlockOutcome::Cancelled(r)) => assert_eq!(r.reason, PayStopReason::Cancelled),
            other => panic!("expected Cancelled, got {other:?}"),
        }
        assert_eq!(after.state_hash(), before);
    }

    #[test]
    fn req_turn_002_declare_pending_leaves_no_checkpoint() {
        // REQ-TURN-002; CR 509.1e: the payment window propagates as Pending with nothing
        // changed and no checkpoint open.
        let h = taxed(&[1], &[11]);
        let before = h.state_hash();
        let procedure = |s: &mut H, ctx: &mut ChoiceContext<'_>| {
            let mut inner = Transactions::new(s.clone());
            let r = declare_blockers(&mut inner, ctx, &decl(&[(1, &[11])]));
            assert!(matches!(r, Err(Interrupt::Pending(_))));
            assert_eq!(inner.depth(), 0);
            assert_eq!(inner.state().state_hash(), before);
            r
        };
        let session = ChoiceSession::start(h, procedure).expect("start");
        let pending = session.pending().expect("asks to pay");
        assert_eq!(pending.choice_type, ChoiceType::PayManaAndCosts);
        assert_eq!(session.state_hash(), before);
    }

    #[test]
    fn req_turn_002_declare_undeterminable_cost_rolls_back() {
        // REQ-TURN-002; CR 509.1d, 734.1: {X} can't be locked in: RolledBack(UnpayableCost).
        let h =
            H::new(&[1], &[11]).with_rules(&[fx(1, RuleKind::BlockCost).cost(vec![mana("{X}")])]);
        let before = h.state_hash();
        let (after, out) = run(h, &decl(&[(1, &[11])]));
        match out {
            Ok(BlockOutcome::RolledBack(r)) => assert_eq!(r.reason, PayStopReason::UnpayableCost),
            other => panic!("expected RolledBack, got {other:?}"),
        }
        assert_eq!(after.state_hash(), before);
    }

    #[test]
    fn req_turn_002_declared_blocker_left_during_payment_still_blocks_attacker() {
        // REQ-TURN-002; CR 509.1g-h: blocker 2 leaves the defender's control while the cost is
        // paid: it doesn't become a blocking creature, but attacker 12 still becomes blocked
        // (it had a declared blocker) and the events are those of the declaration.
        let mut h = H::new(&[1, 2], &[11, 12]).with_rules(&[fx(1, RuleKind::BlockCost)
            .blockers(&[1])
            .cost(vec![CostAST::TapSource])]);
        h.lose_on_pay = vec![o(2)];
        let d = decl(&[(1, &[11]), (2, &[12])]);
        let (h, out) = run(h, &d);
        assert_eq!(
            out,
            Ok(BlockOutcome::Declared {
                blocked: ids(&[11, 12]),
                unblocked: vec![]
            })
        );
        assert_eq!(h.blocking, decl(&[(1, &[11])]));
        assert_eq!(h.blocked_calls, vec![(o(11), true), (o(12), true)]);
        assert_eq!(h.triggers.len(), 1);
        assert_eq!(h.triggers[0].blocks, ids(&[1, 2]));
    }

    #[test]
    fn req_turn_002_declare_keeps_outer_checkpoint() {
        // REQ-TURN-002; CR 734.1: an outer checkpoint stays open.
        let mut txn = Transactions::new(H::new(&[1], &[11]));
        let outer = txn.checkpoint();
        let mut ctx = ChoiceContext::auto_default();
        let out = declare_blockers(&mut txn, &mut ctx, &decl(&[(7, &[11])]));
        assert_eq!(
            out,
            Ok(BlockOutcome::Illegal(BlockIllegal::NotEligible(o(7))))
        );
        assert_eq!(txn.depth(), 1);
        txn.commit(outer).expect("outer is innermost");
    }

    // -----------------------------------------------------------------------------------------
    // Payload (SRS 15.3)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_payload_validates_legal_submission() {
        // REQ-TURN-002; CR 509.1a: the DECLARE_BLOCKERS payload accepts a legal declaration and
        // rejects one over capacity.
        let h = H::new(&[1, 2], &[11, 12]).with_rules(&[
            fx(1, RuleKind::BlockCapacity)
                .blockers(&[1])
                .with("additional", json!(1)),
            fx(2, RuleKind::BlockRestriction)
                .blockers(&[2])
                .attackers(&[12]),
        ]);
        let options = block_options(&h);
        let payload = declare_blockers_payload(&options);
        assert_eq!(
            payload,
            ChoicePayload::DeclareBlockers {
                blockers: vec![(o(1), ids(&[11, 12]), 2), (o(2), ids(&[11]), 1)]
            }
        );
        let request = |payload: ChoicePayload| PendingChoiceRequest {
            request_id: RequestId::new(0),
            chooser: p(2),
            choice_type: ChoiceType::DeclareBlockers,
            reason: ChoiceReason {
                cr: "CR 509.1".to_owned(),
                source: None,
            },
            min: 0,
            max: 2,
            hidden: false,
            reveal_to: Vec::new(),
            default_on_timeout: ChoiceResponse::SubmitBlockers { blocks: Vec::new() },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 0,
                max: 2,
                rule: ValidatorRule::Payload,
            }),
            payload,
        };
        let req = request(payload);
        let d = decl(&[(1, &[11, 12]), (2, &[11])]);
        assert!(check_block_declaration(&h, &d).is_ok());
        let response = ChoiceResponse::SubmitBlockers {
            blocks: d
                .iter()
                .map(|(&b, s)| (b, s.iter().copied().collect()))
                .collect(),
        };
        assert_eq!(req.validate(&response), Ok(()));
        let bad = ChoiceResponse::SubmitBlockers {
            blocks: vec![(o(2), ids(&[12]))],
        };
        assert!(req.validate(&bad).is_err());
    }

    // -----------------------------------------------------------------------------------------
    // apply_blocks (CR 509.1g-h, 506.4)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_apply_blocks_blocked_persists() {
        // REQ-TURN-002; CR 509.1g-h, 506.4: blocking sets and blocked flags; removing every
        // blocker from combat leaves the attacker blocked.
        let mut perms = Permanents::new();
        for id in [1, 2, 11, 12] {
            perms.enter(o(id), p(1), 1).expect("enter");
        }
        for a in [11, 12] {
            perms
                .set_attack(
                    o(a),
                    PermAttack::Attacking(Some(AttackTarget::Player(p(2)))),
                )
                .expect("attack");
        }
        perms.set_blocked(o(12), true).expect("stale");
        let d = decl(&[(1, &[11]), (2, &[11]), (3, &[])]);
        apply_blocks(&mut perms, &ids(&[12, 11]), &d).expect("apply");
        let combat = |perms: &Permanents, id: u64| perms.get(o(id)).expect("held").combat().clone();
        assert_eq!(combat(&perms, 1).blocking, [o(11)].into_iter().collect());
        assert_eq!(combat(&perms, 2).blocking, [o(11)].into_iter().collect());
        assert!(combat(&perms, 11).blocked);
        assert!(!combat(&perms, 12).blocked);
        perms.remove_from_combat(o(1)).expect("remove");
        perms.remove_from_combat(o(2)).expect("remove");
        assert!(combat(&perms, 11).blocked, "CR 509.1h: remains blocked");
        assert!(combat(&perms, 1).blocking.is_empty());
        // An unknown id changes nothing.
        let snapshot = perms.clone();
        assert_eq!(
            apply_blocks(&mut perms, &ids(&[11]), &decl(&[(1, &[99])])),
            Err(PermanentError::UnknownObject(o(99)))
        );
        assert_eq!(
            apply_blocks(&mut perms, &ids(&[98]), &decl(&[(1, &[11])])),
            Err(PermanentError::UnknownObject(o(98)))
        );
        assert_eq!(perms, snapshot);
    }

    // -----------------------------------------------------------------------------------------
    // Property tests: brute force against the solver (hand-rolled deterministic generator)
    // -----------------------------------------------------------------------------------------

    /// xorshift64 (test-only generator, not the engine PRNG).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        fn coin(&mut self) -> bool {
            self.next() & 1 == 1
        }

        fn subset(&mut self, from: &[u64]) -> Vec<u64> {
            from.iter().copied().filter(|_| self.coin()).collect()
        }

        fn pick(&mut self, len: usize) -> usize {
            usize::try_from(self.below(u64::try_from(len).unwrap())).unwrap()
        }
    }

    /// An independently evaluated (blockers, attackers) selector pair (None = absent).
    #[derive(Clone, Debug, Default)]
    struct Spec {
        blockers: Option<Vec<u64>>,
        attackers: Option<Vec<u64>>,
    }

    impl Spec {
        fn sel_b(&self, b: u64) -> bool {
            self.blockers.as_ref().is_none_or(|v| v.contains(&b))
        }

        fn sel_a(&self, a: u64) -> bool {
            self.attackers.as_ref().is_none_or(|v| v.contains(&a))
        }

        fn apply(&self, mut f: Fx) -> Fx {
            if let Some(b) = &self.blockers {
                f = f.blockers(b);
            }
            if let Some(a) = &self.attackers {
                f = f.attackers(a);
            }
            f
        }
    }

    #[derive(Clone, Debug)]
    struct Ev {
        attackers: Option<Vec<u64>>,
        only_by: Option<Vec<(u64, u64)>>,
        min: Option<u64>,
        max: Option<u64>,
    }

    #[derive(Clone, Debug)]
    struct CapSpec {
        blockers: Option<Vec<u64>>,
        unbounded: bool,
        max: Option<u64>,
        additional: Option<u64>,
    }

    struct Instance {
        host: H,
        blockers: Vec<u64>,
        attackers: Vec<u64>,
        pairs: Vec<Spec>,
        alones: Vec<Spec>,
        evasions: Vec<Ev>,
        requirements: Vec<Spec>,
        per_attacker: Vec<Vec<u64>>,
        costs: Vec<Spec>,
        caps: Vec<CapSpec>,
    }

    fn gen_spec(rng: &mut Rng, blockers: &[u64], attackers: &[u64]) -> Spec {
        Spec {
            blockers: rng.coin().then(|| rng.subset(blockers)),
            attackers: rng.coin().then(|| rng.subset(attackers)),
        }
    }

    fn gen_instance(rng: &mut Rng, include_attackers: bool) -> Instance {
        let nb = 1 + rng.below(5);
        let na = 1 + rng.below(4);
        let blockers: Vec<u64> = (1..=nb).collect();
        let attackers: Vec<u64> = (11..=10 + na).collect();
        let mut host = H::new(&blockers, &attackers);
        // An ineligible blocker and an attacker this player can't block.
        host.cands.push(BlockCandidate {
            tapped: true,
            ..ready(9)
        });
        let mut fxs = Vec::new();
        let mut id = 1;
        let mut pairs = Vec::new();
        let mut alones = Vec::new();
        for _ in 0..rng.below(3) {
            let s = gen_spec(rng, &blockers, &attackers);
            if rng.below(3) == 0 {
                fxs.push(
                    s.apply(fx(id, RuleKind::BlockRestriction))
                        .with("notAlone", json!(true)),
                );
                alones.push(s);
            } else {
                fxs.push(s.apply(fx(id, RuleKind::BlockRestriction)));
                pairs.push(s);
            }
            id += 1;
        }
        let mut evasions = Vec::new();
        for _ in 0..rng.below(3) {
            let ev = Ev {
                attackers: rng.coin().then(|| rng.subset(&attackers)),
                only_by: (rng.below(3) == 0).then(|| {
                    let mut v = Vec::new();
                    for &b in &blockers {
                        for &a in &attackers {
                            if rng.below(4) != 0 {
                                v.push((b, a));
                            }
                        }
                    }
                    v
                }),
                min: rng.coin().then(|| rng.below(4)),
                max: (rng.below(3) == 0).then(|| rng.below(4)),
            };
            let mut f = fx(id, RuleKind::Evasion);
            if let Some(a) = &ev.attackers {
                f = f.attackers(a);
            }
            if let Some(v) = &ev.only_by {
                f = f.only_by(v);
            }
            if let Some(n) = ev.min {
                f = f.with("minBlockers", json!(n));
            }
            if let Some(n) = ev.max {
                f = f.with("maxBlockers", json!(n));
            }
            fxs.push(f);
            evasions.push(ev);
            id += 1;
        }
        let mut requirements = Vec::new();
        for _ in 0..rng.below(5) {
            let s = gen_spec(rng, &blockers, &attackers);
            fxs.push(s.apply(fx(id, RuleKind::BlockRequirement)));
            requirements.push(s);
            id += 1;
        }
        let mut costs = Vec::new();
        for _ in 0..rng.below(2) {
            let s = gen_spec(rng, &blockers, &attackers);
            let per = if rng.coin() {
                "EACH_BLOCK"
            } else {
                "EACH_BLOCKER"
            };
            fxs.push(
                s.apply(fx(id, RuleKind::BlockCost))
                    .with("per", json!(per))
                    .cost(vec![CostAST::TapSource]),
            );
            costs.push(s);
            id += 1;
        }
        let mut caps = Vec::new();
        for _ in 0..rng.below(3) {
            let c = CapSpec {
                blockers: rng.coin().then(|| rng.subset(&blockers)),
                unbounded: rng.below(6) == 0,
                max: rng.coin().then(|| rng.below(4)),
                additional: rng.coin().then(|| rng.below(2)),
            };
            let mut f = fx(id, RuleKind::BlockCapacity);
            if let Some(b) = &c.blockers {
                f = f.blockers(b);
            }
            if c.unbounded {
                f = f.with("max", json!("UNBOUNDED"));
            } else if let Some(m) = c.max {
                f = f.with("max", json!(m));
            }
            if let Some(n) = c.additional {
                f = f.with("additional", json!(n));
            }
            fxs.push(f);
            caps.push(c);
            id += 1;
        }
        let mut per_attacker = Vec::new();
        if include_attackers {
            for _ in 0..=rng.below(2) {
                let group = rng.subset(&attackers);
                fxs.push(
                    fx(id, RuleKind::BlockRequirement)
                        .attackers(&group)
                        .with("perAttacker", json!(true)),
                );
                per_attacker.push(group);
                id += 1;
            }
        }
        host.rules = rules(&fxs);
        Instance {
            host,
            blockers,
            attackers,
            pairs,
            alones,
            evasions,
            requirements,
            per_attacker,
            costs,
            caps,
        }
    }

    type Decl = Vec<(u64, Vec<u64>)>;

    impl Instance {
        fn cap(&self, b: u64) -> Option<u64> {
            let sel: Vec<&CapSpec> = self
                .caps
                .iter()
                .filter(|c| c.blockers.as_ref().is_none_or(|v| v.contains(&b)))
                .collect();
            if sel.iter().any(|c| c.unbounded) {
                return None;
            }
            let add: u64 = sel.iter().map(|c| c.additional.unwrap_or(0)).sum();
            let max = sel.iter().filter_map(|c| c.max).max().unwrap_or(0);
            Some((1 + add).max(max))
        }

        fn ev_sel(ev: &Ev, a: u64) -> bool {
            ev.attackers.as_ref().is_none_or(|v| v.contains(&a))
        }

        fn pair_ok(&self, b: u64, a: u64) -> bool {
            !self.pairs.iter().any(|s| s.sel_b(b) && s.sel_a(a))
                && self.evasions.iter().all(|ev| {
                    !Instance::ev_sel(ev, a)
                        || ev.only_by.as_ref().is_none_or(|v| v.contains(&(b, a)))
                })
        }

        fn local_ok(&self, b: u64, set: &[u64]) -> bool {
            self.cap(b).is_none_or(|c| set.len() as u64 <= c)
                && set.iter().all(|&a| self.pair_ok(b, a))
        }

        fn group_ok(&self, d: &Decl) -> bool {
            let declared: Vec<u64> = d
                .iter()
                .filter(|(_, s)| !s.is_empty())
                .map(|(b, _)| *b)
                .collect();
            let alone_ok =
                !(declared.len() == 1 && self.alones.iter().any(|s| s.sel_b(declared[0])));
            let counts_ok = self.attackers.iter().all(|&a| {
                let k = d.iter().filter(|(_, s)| s.contains(&a)).count() as u64;
                k == 0
                    || self.evasions.iter().all(|ev| {
                        !Instance::ev_sel(ev, a)
                            || (ev.min.is_none_or(|m| k >= m) && ev.max.is_none_or(|m| k <= m))
                    })
            });
            alone_ok && counts_ok
        }

        fn score(&self, d: &Decl) -> u64 {
            let mut n = 0;
            for (b, s) in d {
                if s.is_empty() || !self.blockers.contains(b) {
                    continue;
                }
                n += self
                    .requirements
                    .iter()
                    .filter(|r| r.sel_b(*b) && s.iter().any(|&a| r.sel_a(a)))
                    .count() as u64;
            }
            for group in &self.per_attacker {
                for a in group {
                    n += u64::from(
                        d.iter()
                            .any(|(b, s)| self.blockers.contains(b) && s.contains(a)),
                    );
                }
            }
            n
        }

        fn gated(&self, d: &Decl) -> bool {
            d.iter().any(|(b, s)| {
                s.iter()
                    .any(|&a| self.costs.iter().any(|c| c.sel_b(*b) && c.sel_a(a)))
            })
        }

        fn subsets(&self) -> Vec<Vec<u64>> {
            let mut out = vec![Vec::new()];
            for &a in &self.attackers {
                let grown: Vec<Vec<u64>> = out
                    .iter()
                    .map(|s| {
                        let mut x = s.clone();
                        x.push(a);
                        x
                    })
                    .collect();
                out.extend(grown);
            }
            out
        }

        /// Every declaration satisfying the per-blocker conditions (capacity and pairs).
        fn all_local(&self) -> Vec<Decl> {
            let subsets = self.subsets();
            let mut out: Vec<Decl> = vec![Vec::new()];
            for &b in &self.blockers {
                let mut next = Vec::new();
                for d in &out {
                    for s in &subsets {
                        if self.local_ok(b, s) {
                            let mut x = d.clone();
                            x.push((b, s.clone()));
                            next.push(x);
                        }
                    }
                }
                out = next;
            }
            out
        }
    }

    fn to_decl(d: &Decl) -> BlockDeclaration {
        d.iter()
            .map(|(b, s)| (o(*b), s.iter().map(|&a| o(a)).collect()))
            .collect()
    }

    #[test]
    fn req_turn_002_property_solver_matches_brute_force() {
        compare_all_declarations(false);
    }

    #[test]
    fn req_turn_002_property_per_attacker_matches_brute_force() {
        compare_all_declarations(true);
    }

    fn compare_all_declarations(include_attackers: bool) {
        // REQ-TURN-002; CR 509.1a-c, 506.5, 702.111b: on random small boards (<= 5 blockers,
        // <= 4 attackers) max_block_requirements equals the brute-force maximum over every
        // declaration obeying every restriction without a cost, and check_block_declaration
        // accepts exactly the declarations that obey every restriction and reach it.
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let (mut with_max, mut with_group, mut with_paid, mut rounds) = (0, 0, 0, 0);
        while rounds < 250 {
            let inst = gen_instance(&mut rng, include_attackers);
            let all = inst.all_local();
            if all.len() > 40_000 {
                continue;
            }
            rounds += 1;
            let max = all
                .iter()
                .filter(|d| inst.group_ok(d) && !inst.gated(d))
                .map(|d| inst.score(d))
                .max()
                .unwrap_or(0);
            assert_eq!(max_block_requirements(&inst.host), max, "round {rounds}");
            with_max += usize::from(max > 0);
            with_group += usize::from(all.iter().any(|d| !inst.group_ok(d)));
            // Every declaration if few, otherwise a deterministic sample, plus random
            // declarations breaking the per-blocker conditions.
            let step = all.len() / 400 + 1;
            let mut sample: Vec<Decl> = all.iter().step_by(step).cloned().collect();
            for _ in 0..20 {
                let subsets = inst.subsets();
                let mut d: Decl = Vec::new();
                for &b in inst.blockers.iter().chain([9].iter()) {
                    if rng.below(3) != 0 {
                        d.push((b, subsets[rng.pick(subsets.len())].clone()));
                    }
                }
                if rng.below(4) == 0 {
                    // One entry per blocker, as in a BlockDeclaration.
                    d.retain(|(b, _)| *b != 1);
                    d.push((1, vec![99]));
                }
                sample.push(d);
            }
            for d in &sample {
                let legal_local = d.iter().all(|(b, s)| {
                    s.is_empty()
                        || (inst.blockers.contains(b)
                            && s.iter().all(|a| inst.attackers.contains(a))
                            && inst.local_ok(*b, s))
                });
                let want = legal_local && inst.group_ok(d) && inst.score(d) >= max;
                let got = check_block_declaration(&inst.host, &to_decl(d));
                assert_eq!(got.is_ok(), want, "round {rounds}: {d:?} -> {got:?}");
                if let Ok(n) = got {
                    assert_eq!(n, inst.score(d));
                    if block_costs(&inst.host, &to_decl(d)).is_empty() {
                        assert_eq!(n, max, "round {rounds}: {d:?}");
                    }
                    with_paid += usize::from(n > max);
                }
                assert_eq!(
                    block_requirements_obeyed(&inst.host, &to_decl(d)),
                    inst.score(d)
                );
            }
            // Deterministic and independent of the host's list order (R3).
            let mut shuffled = inst.host.clone();
            shuffled.cands.reverse();
            shuffled.atk.reverse();
            assert_eq!(block_options(&inst.host), block_options(&shuffled));
        }
        // The generator is not vacuous.
        assert!(with_max > 50, "{with_max}");
        assert!(with_group > 50, "{with_group}");
        assert!(with_paid > 0, "{with_paid}");
    }

    fn random_json(rng: &mut Rng, depth: u32) -> Value {
        match rng.below(if depth == 0 { 6 } else { 8 }) {
            0 => Value::Null,
            1 => Value::Bool(rng.coin()),
            2 => json!(rng.next()),
            3 => json!(rng.below(5)),
            4 => json!(["UNBOUNDED", "EACH_BLOCK", "EACH_BLOCKER", "x", ""][rng.pick(5)]),
            5 => json!(-1 - i64::try_from(rng.below(3)).unwrap()),
            6 => Value::Array(
                (0..rng.below(4))
                    .map(|_| random_json(rng, depth - 1))
                    .collect(),
            ),
            _ => {
                let keys = ["ids", "pairs", "n", "attackers"];
                let mut m = serde_json::Map::new();
                for _ in 0..rng.below(4) {
                    let k = keys[rng.pick(keys.len())];
                    m.insert(k.to_owned(), random_json(rng, depth - 1));
                }
                Value::Object(m)
            }
        }
    }

    #[test]
    fn req_turn_002_random_params_never_panic() {
        // REQ-TURN-002; R12: random untrusted params of every block kind are ignored or
        // applied, never a panic; results are deterministic.
        let keys = [
            "blockers",
            "attackers",
            "notAlone",
            "blockedOnlyBy",
            "minBlockers",
            "maxBlockers",
            "per",
            "max",
            "additional",
            "other",
        ];
        let kinds = [
            RuleKind::BlockRestriction,
            RuleKind::BlockRequirement,
            RuleKind::BlockCost,
            RuleKind::BlockCapacity,
            RuleKind::Evasion,
        ];
        let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
        for _ in 0..300 {
            let mut fxs = Vec::new();
            for id in 1..=1 + rng.below(4) {
                let mut f = fx(id, kinds[rng.pick(kinds.len())]);
                for _ in 0..rng.below(5) {
                    let k = keys[rng.pick(keys.len())];
                    f = f.with(k, random_json(&mut rng, 3));
                }
                if rng.coin() {
                    f = f.cost(vec![mana("{1}")]);
                }
                fxs.push(f);
            }
            let h = H::new(&[1, 2, 3], &[11, 12]).with_rules(&fxs);
            let options = block_options(&h);
            assert_eq!(options, block_options(&h));
            let _ = declare_blockers_payload(&options);
            for d in [
                decl(&[]),
                decl(&[(1, &[11])]),
                decl(&[(1, &[11, 12]), (2, &[11])]),
                decl(&[(1, &[11]), (2, &[12]), (3, &[12])]),
            ] {
                let r = check_block_declaration(&h, &d);
                assert_eq!(r, check_block_declaration(&h, &d));
                let _ = total_block_cost(&block_costs(&h, &d));
                let _ = block_requirements_obeyed(&h, &d);
                let (_, out) = run(h.clone(), &d);
                assert!(out.is_ok());
            }
        }
    }
}

#[cfg(test)]
#[path = "block_tests.rs"]
mod block_tests;
