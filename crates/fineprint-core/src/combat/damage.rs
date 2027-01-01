// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The combat damage step (REQ-TURN-002, REQ-NET-003; CR 510, 702.19, 702.2c, 702.22j-k,
//! 511.3): which creatures assign combat damage in each damage step, who chooses each
//! division, the `DIVIDE_VALUE` requests with trample lethal floors, the validation of the whole
//! assignment with rollback and redo, the simultaneous dealing and the end-of-combat removal.
//!
//! # Seam
//!
//! Everything is written against [`DamageHost`], an object-safe, card-agnostic seam (R4): the
//! host reports the active player, the defending players in turn order, the attacking and
//! blocking creatures, each creature's [`CombatantFacts`] (controller, the power it assigns,
//! toughness, marked damage, first strike, double strike, deathtouch and its [`Trample`]
//! variant), what each attacker is attacking ([`Attacked`]), the blocked flag and the blocking
//! relation, and the banding facts of CR 702.22j-k. The host translates its rule kinds and
//! keyword macros into these facts; this module never reads a rule kind, a keyword or a card
//! (R4). [`DamageState`] adds the one mutation: [`DamageState::deal_combat_damage`], which
//! deals a whole damage step as one batch (CR 510.2).
//!
//! # Conventions
//!
//! - A creature for which [`DamageHost::facts`] is `None` is not on the battlefield: it assigns
//!   nothing and is never a recipient.
//! - Power, toughness and loyalty are untrusted (R12): a power of 0 or less assigns nothing
//!   (CR 510.1a), a toughness of 0 or less needs no lethal damage, every sum saturates, nothing
//!   panics.
//! - Determinism (R3): only `Vec`, `BTreeMap` and `BTreeSet`; every iteration is in ascending
//!   id order or the fixed APNAP order; no floats; host lists are collapsed into sets first, so
//!   their order and duplicates never matter.
//!
//! # Procedure
//!
//! [`begin_damage`] takes the CR 510.4 snapshot as the combat damage step begins: one step
//! ([`DamageStep::Only`]) or two ([`DamageStep::First`] then [`DamageStep::Second`]).
//! [`participants`] reads which creatures assign in a step from that snapshot and the current
//! state (CR 510.4, 702.7c, 702.4c-d); whether a creature dealt damage in the first step is not
//! a criterion.
//!
//! [`combat_damage_step`] assigns in the CR 510.1 / 802.5 order: the participating attackers in
//! ascending id order, then the participating blockers grouped by controller in APNAP order
//! (the active player, then [`DamageHost::defending_players`], then any other controller in
//! ascending id order), ascending id within a controller. A creature that is both attacking and
//! blocking assigns once per role, attacker role first. Each player's group (the attackers and
//! the active player's blockers form the first group) is validated as a whole with
//! [`check_assignment`] (CR 510.1e); an illegal group is discarded and asked again from its
//! first creature (CR 734.1), at most [`MAX_ASSIGNMENT_ATTEMPTS`] times, after which every
//! request of that group takes its default answer (floors first, the remainder to the first
//! recipient). There is no damage-assignment-order step or prompt (SRS 5.2).
//!
//! Each creature's damage (CR 510.1a-d, 702.19b-f):
//!
//! - Except for trample over luminaries (CR 702.19c), an unblocked attacker assigns
//!   everything to what it attacks: [`Attacked::Player`],
//!   [`Attacked::Luminary`] or [`Attacked::Battle`]; nothing when it attacks
//!   [`Attacked::Nothing`] or [`Attacked::RemovedLuminary`] (CR 510.1b, 506.4c), except a
//!   creature with trample over luminaries attacking a removed luminary, which assigns
//!   everything to the defending player (CR 702.19e). A battle that stops being attacked is
//!   reported by the host as [`Attacked::Nothing`] (CR 506.4, 506.4c), so its unblocked
//!   attackers deal nothing and its blocked tramplers can assign only to their blockers.
//! - A blocked attacker (CR 509.1h: still blocked when every blocker is gone) divides freely
//!   among its blockers (minimum 0 each, CR 510.1c); one blocker takes everything without a
//!   request; none left assigns nothing.
//! - Trample (CR 702.19b): the request lists the blockers (ascending) and then the attacked
//!   recipient(s); each blocker's minimum is its [`lethal_floor`] counting marked damage, damage
//!   already assigned to it earlier in this pass and the attacker's deathtouch (CR 702.2c).
//!   Trample over luminaries attacking a luminary (CR 702.19c) also lists the
//!   luminary (minimum: its loyalty less damage already assigned to it) and its controller.
//!   When the minimums exceed the total, every minimum is 0 and [`check_assignment`] forbids
//!   damage beyond the blockers. With no blockers left the damage goes to the attacked recipient
//!   as though every blocker had lethal damage (CR 702.19d, 702.19e); attacking nothing, only the
//!   blockers can be assigned; trample without the luminary variant never reaches the
//!   defending player of a removed luminary (CR 702.19f). Excess to a battle has no floor
//!   and stops at the battle.
//! - A blocker divides freely among the attackers it blocks (CR 510.1d; trample has no effect
//!   when blocking, CR 702.19a).
//! - Banding: an attacker blocked by a banding blocker is divided by the defending player named
//!   by [`DamageHost::banding_chooser`] among its blockers only (CR 702.22j); a blocker blocking a
//!   banding attacker is divided by the active player (CR 702.22k). Only the chooser changes,
//!   never the order.
//!
//! Then all damage is dealt at once (CR 510.2): one [`DamageState::deal_combat_damage`] call with
//! every non-zero damage, sorted by (source, target), and only if there is any (CR 120.8). No
//! priority, trigger or checkpoint comes between assignment and dealing. [`end_combat`] removes
//! every creature, battle and luminary from combat (CR 511.3).
//!
//! # Scope
//!
//! Out of scope: the bus wiring and the results of damage (lifelink, infect, wither, toxic, the
//! deathtouch flag, defense and loyalty counters, CR 120.3c, 120.3h), banding declaration
//! (CR 702.22c-i), "as though it weren't blocked" (no CR text), the end-of-combat step's
//! sequencing and triggers, and creatures put onto the battlefield attacking.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST};

use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceReason, ChoiceResponse, ChoiceTarget, Generated, Interrupt,
    ResolvedCandidates, ResolvedChoice, ResolvedDivision, generate_request,
};
use crate::events::DamageTarget;
use crate::permanent::Permanents;
use crate::txn::{Transactional, Transactions};

/// How many times one player's assignment is asked (the first time included) before every
/// request of that player's group takes its default answer (CR 510.1e redo cap; R12: a player
/// who keeps submitting illegal assignments cannot stall the game).
pub const MAX_ASSIGNMENT_ATTEMPTS: u32 = 4;

/// Trample variants of CR 702.19 (an attacking creature's own ability; no effect when blocking,
/// CR 702.19a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trample {
    /// No trample.
    None,
    /// Trample (CR 702.19b).
    Trample,
    /// Trample over luminaries (CR 702.19c).
    OverLuminaries,
}

/// The facts about one attacking or blocking creature the host reads from the state (R4: no
/// names, no keywords read here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CombatantFacts {
    /// The creature's controller.
    pub controller: PlayerId,
    /// What the creature assigns (CR 510.1a; the host applies any "assigns damage equal to its
    /// toughness" rule). 0 or less assigns nothing.
    pub power: i64,
    /// Its toughness (CR 120.6).
    pub toughness: i64,
    /// Damage already marked on it (CR 120.6).
    pub marked_damage: u64,
    /// It has first strike (CR 510.4).
    pub first_strike: bool,
    /// It has double strike (CR 510.4).
    pub double_strike: bool,
    /// It has deathtouch (CR 702.2c).
    pub deathtouch: bool,
    /// Its trample variant (CR 702.19).
    pub trample: Trample,
}

/// What an attacking creature is attacking right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attacked {
    /// Attacking nothing (its luminary or battle left combat, CR 506.4c).
    Nothing,
    /// Attacking a player.
    Player(PlayerId),
    /// Attacking a luminary.
    Luminary {
        /// The luminary.
        id: ObjectId,
        /// Its loyalty now (CR 702.19c).
        loyalty: u64,
        /// Its controller (CR 702.19c).
        controller: PlayerId,
    },
    /// Attacking a battle.
    Battle {
        /// The battle.
        id: ObjectId,
    },
    /// Attacked a luminary that was removed from combat; the defending player
    /// (CR 702.19e, 702.19f).
    RemovedLuminary {
        /// The defending player.
        defending_player: PlayerId,
    },
}

/// The read-only, card-agnostic seam of the combat damage step (REQ-TURN-002; R4). Object-safe:
/// used as `&dyn DamageHost`.
pub trait DamageHost {
    /// The active player.
    fn active_player(&self) -> PlayerId;
    /// The other players that may control blockers, in turn order after the active player
    /// (CR 802.5 APNAP).
    fn defending_players(&self) -> Vec<PlayerId>;
    /// Attacking creatures currently in combat (any order; duplicates collapse). Includes those
    /// attacking nothing.
    fn attackers(&self) -> Vec<ObjectId>;
    /// Blocking creatures currently in combat (any order; duplicates collapse).
    fn blockers(&self) -> Vec<ObjectId>;
    /// `None`: the creature is not on the battlefield (it assigns nothing and is not a
    /// recipient).
    fn facts(&self, creature: ObjectId) -> Option<CombatantFacts>;
    /// What `attacker` is attacking now.
    fn attacked(&self, attacker: ObjectId) -> Attacked;
    /// Whether `attacker` is blocked (CR 509.1h: stays true after every blocker is removed).
    fn is_blocked(&self, attacker: ObjectId) -> bool;
    /// Creatures currently blocking `attacker` that are still in combat and on the battlefield.
    fn blockers_of(&self, attacker: ObjectId) -> BTreeSet<ObjectId>;
    /// Attackers `blocker` currently blocks that are still in combat.
    fn blocking(&self, blocker: ObjectId) -> BTreeSet<ObjectId>;
    /// CR 702.22j: `Some(the defending player who chooses)` if `attacker` is blocked by a
    /// creature with banding, or by a "bands with other [quality]" creature and another
    /// [quality] creature (the host evaluates the quality); else `None`.
    fn banding_chooser(&self, attacker: ObjectId) -> Option<PlayerId>;
    /// CR 702.22k: true if `blocker` is blocking a creature with banding, or both a "bands with
    /// other [quality]" creature and another [quality] creature.
    fn blocks_banding(&self, blocker: ObjectId) -> bool;
    /// CR 510.1c. The recipients of `attacker`'s damage if its controller has chosen to divide it
    /// among the defending player and the creatures that player controls, whether it is blocked
    /// or not.
    fn divided(&self, _attacker: ObjectId) -> Option<Vec<DamageTarget>> {
        None
    }
}

/// One damage that will be dealt (CR 510.2). `amount` > 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CombatDamage {
    /// The creature dealing the damage.
    pub source: ObjectId,
    /// What it is dealt to.
    pub target: DamageTarget,
    /// How much (more than 0, CR 120.8).
    pub amount: u64,
}

crate::rename::rename_ids!(CombatDamage { source, target } keep { amount });

/// The state the combat damage step runs on: the [`DamageHost`] reads plus the one mutation.
///
/// `Transactional` is a supertrait so the step can run inside [`Transactions`] (the same shape
/// as `BlockState: PayState`).
pub trait DamageState: DamageHost + Transactional {
    /// Deals all `damage` simultaneously as ONE batch (CR 510.2); called once per damage step,
    /// only if non-empty (CR 120.8). Sorted ascending by (source, target). The host emits
    /// `GameEvent::Damage { combat: true }` through the bus.
    fn deal_combat_damage(&mut self, damage: &[CombatDamage]);
}

/// Which damage step is being run (CR 510.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageStep {
    /// The only combat damage step (no first or double strike as the step began).
    Only,
    /// The first of two combat damage steps.
    First,
    /// The second of two combat damage steps.
    Second,
}

/// Snapshot taken as the combat damage step BEGINS (CR 510.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DamageStart {
    /// True iff at least one attacking or blocking creature has first strike or double strike
    /// now.
    pub two_steps: bool,
    /// Every attacker and blocker with first strike or double strike at that moment, ascending.
    pub first_or_double_at_start: BTreeSet<ObjectId>,
}

crate::rename::rename_ids!(DamageStart { first_or_double_at_start } keep { two_steps });

/// Why a whole assignment is illegal (CR 510.1e).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DamageIllegal {
    /// `creature` assigned a total different from its power, or to a recipient it may not
    /// damage.
    BadRecipientOrTotal(ObjectId),
    /// A trampling `creature` assigned to what it attacks without lethal damage on every blocker
    /// (CR 702.19b), or (trample over luminaries attacking a luminary) to the controller
    /// without the loyalty (CR 702.19c).
    TrampleFloorNotMet(ObjectId),
}

/// A complete assignment: per assigning creature, its (recipient, amount) pairs.
pub type Assignment = BTreeMap<ObjectId, Vec<(DamageTarget, u64)>>;

/// The result of one combat damage step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DamageOutcome {
    /// Everything dealt in this step, sorted as for [`DamageState::deal_combat_damage`] (empty:
    /// nothing was dealt).
    pub dealt: Vec<CombatDamage>,
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The amount a creature with `power` assigns (CR 510.1a): 0 for a power of 0 or less.
fn assigns(power: i64) -> u64 {
    u64::try_from(power).unwrap_or(0)
}

/// The creatures of `list` that are on the battlefield, ascending, without duplicates.
fn live(host: &dyn DamageHost, list: impl IntoIterator<Item = ObjectId>) -> BTreeSet<ObjectId> {
    list.into_iter()
        .filter(|&c| host.facts(c).is_some())
        .collect()
}

/// Every attacking or blocking creature on the battlefield, ascending.
fn combatants(host: &dyn DamageHost) -> BTreeSet<ObjectId> {
    live(host, host.attackers().into_iter().chain(host.blockers()))
}

/// Total damage assigned to `target` in `assignment`, leaving out `except`'s own assignment.
fn assigned_to(assignment: &Assignment, target: DamageTarget, except: Option<ObjectId>) -> u64 {
    assignment
        .iter()
        .filter(|(c, _)| Some(**c) != except)
        .flat_map(|(_, pairs)| pairs.iter())
        .filter(|(t, _)| *t == target)
        .fold(0u64, |acc, (_, a)| acc.saturating_add(*a))
}

fn to_choice(t: DamageTarget) -> ChoiceTarget {
    match t {
        DamageTarget::Player(p) => ChoiceTarget::Player(p),
        DamageTarget::Object(o) => ChoiceTarget::Object(o),
    }
}

/// How an attacking creature's damage may be divided now.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AttackKind {
    /// Unblocked: everything to the only recipient, if any (CR 510.1b, 702.19e).
    Unblocked,
    /// Blocked, divided freely among the blockers by its controller (CR 510.1c), or by the
    /// banding chooser (CR 702.22j).
    Free(PlayerId),
    /// Blocked with trample (CR 702.19b-f); `pw` is the luminary of CR 702.19c
    /// (id, loyalty, controller) when the variant applies.
    Trample(Option<(ObjectId, u64, PlayerId)>),
}

/// The legal recipients of an attacking creature, in request order, and how it divides.
struct AttackView {
    kind: AttackKind,
    blockers: Vec<ObjectId>,
    recipients: Vec<DamageTarget>,
}

/// Reads an attacking creature's options (CR 510.1b-c, 702.19b-f, 702.22j).
fn attack_view(host: &dyn DamageHost, attacker: ObjectId, f: &CombatantFacts) -> AttackView {
    let blockers: Vec<ObjectId> = live(host, host.blockers_of(attacker))
        .into_iter()
        .filter(|&b| b != attacker)
        .collect();
    if let Some(recipients) = host.divided(attacker) {
        return AttackView {
            kind: AttackKind::Free(f.controller),
            blockers,
            recipients,
        };
    }
    let attacked = host.attacked(attacker);
    let over = f.trample == Trample::OverLuminaries;
    // CR 509.1h: blocked stays true when the blockers are gone; a reported blocker also blocks.
    let blocked = host.is_blocked(attacker) || !blockers.is_empty();
    if !blocked && !(over && matches!(attacked, Attacked::Luminary { .. })) {
        // CR 510.1b, 506.4c; CR 702.19e: the luminary variant reaches the defending player.
        let recipients = match attacked {
            Attacked::Player(p) => vec![DamageTarget::Player(p)],
            Attacked::Luminary { id, .. } | Attacked::Battle { id } => {
                vec![DamageTarget::Object(id)]
            }
            Attacked::RemovedLuminary { defending_player } if over => {
                vec![DamageTarget::Player(defending_player)]
            }
            Attacked::Nothing | Attacked::RemovedLuminary { .. } => Vec::new(),
        };
        return AttackView {
            kind: AttackKind::Unblocked,
            blockers,
            recipients,
        };
    }
    let mut recipients: Vec<DamageTarget> =
        blockers.iter().map(|&b| DamageTarget::Object(b)).collect();
    // CR 702.22j: the defending player divides among the blockers only (decision D5).
    if let Some(chooser) = host.banding_chooser(attacker)
        && !blockers.is_empty()
    {
        return AttackView {
            kind: AttackKind::Free(chooser),
            blockers,
            recipients,
        };
    }
    if f.trample == Trample::None {
        // CR 510.1c.
        return AttackView {
            kind: AttackKind::Free(f.controller),
            blockers,
            recipients,
        };
    }
    // CR 702.19b-f: the excess recipients after the blockers.
    let mut pw = None;
    let excess = match attacked {
        Attacked::Player(p) => vec![DamageTarget::Player(p)],
        Attacked::Luminary {
            id,
            loyalty,
            controller,
        } if over => {
            // CR 702.19c.
            pw = Some((id, loyalty, controller));
            vec![DamageTarget::Object(id), DamageTarget::Player(controller)]
        }
        Attacked::Luminary { id, .. } | Attacked::Battle { id } => {
            vec![DamageTarget::Object(id)]
        }
        // CR 702.19e.
        Attacked::RemovedLuminary { defending_player } if over => {
            vec![DamageTarget::Player(defending_player)]
        }
        // CR 702.19f, 506.4c.
        Attacked::Nothing | Attacked::RemovedLuminary { .. } => Vec::new(),
    };
    for t in excess {
        if !recipients.contains(&t) {
            recipients.push(t);
        }
    }
    AttackView {
        kind: AttackKind::Trample(pw),
        blockers,
        recipients,
    }
}

/// The attackers a blocking creature may damage and who divides (CR 510.1d, 702.22k).
fn block_view(
    host: &dyn DamageHost,
    blocker: ObjectId,
    f: &CombatantFacts,
) -> (PlayerId, Vec<DamageTarget>) {
    let attackers: BTreeSet<ObjectId> = host.attackers().into_iter().collect();
    let recipients = live(host, host.blocking(blocker))
        .into_iter()
        .filter(|a| *a != blocker && attackers.contains(a))
        .map(DamageTarget::Object)
        .collect();
    // CR 702.22k.
    let chooser = if host.blocks_banding(blocker) {
        host.active_player()
    } else {
        f.controller
    };
    (chooser, recipients)
}

/// The role a creature assigns in (decision D7: a creature that is both assigns once per role).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Attacker,
    Blocker,
}

/// One creature's damage in one role.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Plan {
    /// It assigns nothing.
    Nothing,
    /// It assigns without a choice.
    Fixed(Vec<(DamageTarget, u64)>),
    /// A `DIVIDE_VALUE` request.
    Ask {
        chooser: PlayerId,
        total: u64,
        recipients: Vec<(DamageTarget, u64)>,
        cr: &'static str,
    },
}

/// Plans `creature`'s damage in `role`, counting damage already in `so_far` (decision D6).
fn plan(host: &dyn DamageHost, creature: ObjectId, role: Role, so_far: &Assignment) -> Plan {
    let Some(f) = host.facts(creature) else {
        return Plan::Nothing;
    };
    // CR 510.1a.
    let total = assigns(f.power);
    if total == 0 {
        return Plan::Nothing;
    }
    let (chooser, recipients, cr) = match role {
        Role::Attacker => {
            let view = attack_view(host, creature, &f);
            let (chooser, cr) = match &view.kind {
                AttackKind::Free(c) if *c != f.controller => (*c, "CR 702.22j"),
                AttackKind::Free(c) => (*c, "CR 510.1c"),
                AttackKind::Trample(Some(_)) => (f.controller, "CR 702.19c"),
                AttackKind::Trample(None) => (f.controller, "CR 702.19b"),
                AttackKind::Unblocked => (f.controller, "CR 510.1b"),
            };
            let floors = match &view.kind {
                AttackKind::Trample(pw) => trample_minimums(host, &view, *pw, &f, so_far),
                _ => vec![0; view.recipients.len()],
            };
            let recipients: Vec<(DamageTarget, u64)> =
                view.recipients.into_iter().zip(floors).collect();
            (chooser, recipients, cr)
        }
        Role::Blocker => {
            let (chooser, recipients) = block_view(host, creature, &f);
            let cr = if chooser == f.controller {
                "CR 510.1d"
            } else {
                "CR 702.22k"
            };
            let recipients = recipients.into_iter().map(|t| (t, 0)).collect();
            (chooser, recipients, cr)
        }
    };
    match recipients.len() {
        0 => Plan::Nothing,
        // CR 510.1b-d: one recipient takes everything; CR 702.19d: likewise.
        1 => Plan::Fixed(vec![(recipients[0].0, total)]),
        _ => {
            let floors = recipients
                .iter()
                .fold(0u64, |acc, (_, m)| acc.saturating_add(*m));
            // Decision D8: minimums that can't all be met are all 0.
            let recipients = if floors > total {
                recipients.into_iter().map(|(t, _)| (t, 0)).collect()
            } else {
                recipients
            };
            Plan::Ask {
                chooser,
                total,
                recipients,
                cr,
            }
        }
    }
}

/// The minimums of a trampling attacker's recipients, in `view.recipients` order (CR 702.19b-c,
/// 702.2c, 120.6; REQ-NET-003).
fn trample_minimums(
    host: &dyn DamageHost,
    view: &AttackView,
    pw: Option<(ObjectId, u64, PlayerId)>,
    f: &CombatantFacts,
    so_far: &Assignment,
) -> Vec<u64> {
    view.recipients
        .iter()
        .map(|&t| match t {
            DamageTarget::Object(b) if view.blockers.contains(&b) => {
                host.facts(b).map_or(0, |bf| {
                    lethal_floor(
                        bf.toughness,
                        bf.marked_damage,
                        assigned_to(so_far, t, None),
                        f.deathtouch,
                    )
                })
            }
            DamageTarget::Object(id) => match pw {
                Some((p, loyalty, _)) if p == id => {
                    loyalty.saturating_sub(assigned_to(so_far, t, None))
                }
                _ => 0,
            },
            DamageTarget::Player(_) => 0,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Public procedures
// ---------------------------------------------------------------------------------------------

/// Takes the CR 510.4 snapshot as the combat damage step begins (REQ-TURN-002): whether there
/// are two damage steps and which attackers and blockers have first strike or double strike
/// now. A creature that gains first strike later does not create a first step.
#[must_use]
pub fn begin_damage(host: &dyn DamageHost) -> DamageStart {
    // CR 510.4: "as the combat damage step begins".
    let first_or_double_at_start: BTreeSet<ObjectId> = combatants(host)
        .into_iter()
        .filter(|&c| {
            host.facts(c)
                .is_some_and(|f| f.first_strike || f.double_strike)
        })
        .collect();
    DamageStart {
        two_steps: !first_or_double_at_start.is_empty(),
        first_or_double_at_start,
    }
}

/// The creatures that assign combat damage in `step`, read from the current state, ascending
/// (REQ-TURN-002; CR 510.4, 702.7c, 702.4c, 702.4d).
///
/// - [`DamageStep::Only`]: every attacker and blocker on the battlefield.
/// - [`DamageStep::First`]: those of `start.first_or_double_at_start` that are still attacking
///   or blocking.
/// - [`DamageStep::Second`]: the remaining attackers and blockers that are not in
///   `start.first_or_double_at_start`, plus the remaining ones that have double strike now.
///   Whether a creature dealt damage in the first step is not a criterion (decision D1).
#[must_use]
pub fn participants(
    host: &dyn DamageHost,
    start: &DamageStart,
    step: DamageStep,
) -> BTreeSet<ObjectId> {
    let now = combatants(host);
    match step {
        DamageStep::Only => now,
        // CR 510.4: only creatures with first strike or double strike as the step began.
        DamageStep::First => now
            .intersection(&start.first_or_double_at_start)
            .copied()
            .collect(),
        // CR 510.4, 702.7c, 702.4c-d.
        DamageStep::Second => now
            .into_iter()
            .filter(|c| {
                !start.first_or_double_at_start.contains(c)
                    || host.facts(*c).is_some_and(|f| f.double_strike)
            })
            .collect(),
    }
}

/// The creatures that would assign combat damage in `step`, ascending (CR 510.1a-d).
pub(crate) fn assigning(
    host: &dyn DamageHost,
    start: &DamageStart,
    step: DamageStep,
) -> BTreeSet<ObjectId> {
    groups(host, &participants(host, start, step))
        .into_iter()
        .flatten()
        .filter(|&(c, role)| plan(host, c, role, &Assignment::new()) != Plan::Nothing)
        .map(|(c, _)| c)
        .collect()
}

/// The lethal-damage floor of one blocker (REQ-TURN-002, REQ-NET-003; CR 702.19b, 120.6,
/// 702.2c): 0 if `toughness <= 0` or `marked + other_assigned >= toughness`; else 1 if the
/// assigning source has `deathtouch`; else `toughness - marked - other_assigned`. Saturating.
#[must_use]
pub fn lethal_floor(toughness: i64, marked: u64, other_assigned: u64, deathtouch: bool) -> u64 {
    // CR 120.6: toughness 0 or less needs no damage to be lethal.
    let Ok(t) = u64::try_from(toughness) else {
        return 0;
    };
    // CR 702.19b: marked damage and other creatures' assignments count.
    let already = marked.saturating_add(other_assigned);
    if already >= t {
        0
    } else if deathtouch {
        // CR 702.2c.
        1
    } else {
        t - already
    }
}

/// Checks a whole assignment (REQ-TURN-002; CR 510.1e, 510.1a-d, 702.19b-f, 702.2c, 702.22j-k)
/// against the current state, counting ALL other creatures' assigned damage
/// (order-independent).
///
/// Each listed creature must assign exactly its power (0 if it has no legal recipient, so a
/// creature attacking nothing or blocked by no one must assign nothing), only to its legal
/// recipients; a creature listed in both roles assigns its power once per role with a legal
/// recipient. Zero amounts are ignored. A trampling attacker that assigns anything beyond its
/// blockers must have assigned lethal damage ([`lethal_floor`], counting the other creatures'
/// damage) to every blocker; with trample over luminaries, damage to the luminary's
/// controller also needs damage at least equal to the loyalty on the luminary from all
/// creatures (CR 702.19c). Creatures are checked in ascending id order; the first failure is
/// returned.
///
/// # Errors
/// The first [`DamageIllegal`].
pub fn check_assignment(
    host: &dyn DamageHost,
    assignment: &Assignment,
) -> Result<(), DamageIllegal> {
    let attackers = live(host, host.attackers());
    let blockers = live(host, host.blockers());
    for (&c, pairs) in assignment {
        let mut own: BTreeMap<DamageTarget, u64> = BTreeMap::new();
        for &(t, a) in pairs {
            if a > 0 {
                let e = own.entry(t).or_insert(0);
                *e = e.saturating_add(a);
            }
        }
        let sum = own.values().fold(0u64, |acc, a| acc.saturating_add(*a));
        let Some(f) = host.facts(c) else {
            if sum == 0 {
                continue;
            }
            return Err(DamageIllegal::BadRecipientOrTotal(c));
        };
        let power = assigns(f.power);
        let mut legal: BTreeSet<DamageTarget> = BTreeSet::new();
        let mut expected = 0u64;
        let mut view = None;
        if attackers.contains(&c) {
            let v = attack_view(host, c, &f);
            if !v.recipients.is_empty() {
                expected = expected.saturating_add(power);
            }
            legal.extend(v.recipients.iter().copied());
            view = Some(v);
        }
        if blockers.contains(&c) {
            let (_, r) = block_view(host, c, &f);
            if !r.is_empty() {
                expected = expected.saturating_add(power);
            }
            legal.extend(r);
        }
        if sum != expected || own.keys().any(|t| !legal.contains(t)) {
            return Err(DamageIllegal::BadRecipientOrTotal(c));
        }
        let Some(AttackView {
            kind: AttackKind::Trample(pw),
            blockers: bl,
            ..
        }) = view
        else {
            continue;
        };
        let beyond = own
            .iter()
            .filter(|(t, _)| !matches!(t, DamageTarget::Object(b) if bl.contains(b)))
            .fold(0u64, |acc, (_, a)| acc.saturating_add(*a));
        if beyond == 0 {
            continue;
        }
        // CR 702.19b, 702.2c, 120.6: every blocker has lethal damage first.
        for &b in &bl {
            let t = DamageTarget::Object(b);
            let Some(bf) = host.facts(b) else { continue };
            let floor = lethal_floor(
                bf.toughness,
                bf.marked_damage,
                assigned_to(assignment, t, Some(c)),
                f.deathtouch,
            );
            if own.get(&t).copied().unwrap_or(0) < floor {
                return Err(DamageIllegal::TrampleFloorNotMet(c));
            }
        }
        // CR 702.19c: the controller only after the loyalty is assigned to the luminary.
        if let Some((id, loyalty, controller)) = pw
            && own
                .get(&DamageTarget::Player(controller))
                .copied()
                .unwrap_or(0)
                > 0
            && assigned_to(assignment, DamageTarget::Object(id), None) < loyalty
        {
            return Err(DamageIllegal::TrampleFloorNotMet(c));
        }
    }
    Ok(())
}

/// The assigning creatures of one step in CR 510.1 / 802.5 order, grouped per player whose
/// whole assignment is validated together (CR 510.1e).
fn groups(host: &dyn DamageHost, parts: &BTreeSet<ObjectId>) -> Vec<Vec<(ObjectId, Role)>> {
    let attackers = live(host, host.attackers());
    let blockers = live(host, host.blockers());
    let active = host.active_player();
    // APNAP: the active player, the defending players in turn order, then any other controller.
    let mut order: Vec<PlayerId> = vec![active];
    for p in host.defending_players() {
        if !order.contains(&p) {
            order.push(p);
        }
    }
    let mut by_controller: BTreeMap<PlayerId, Vec<ObjectId>> = BTreeMap::new();
    for &b in blockers.intersection(parts) {
        if let Some(f) = host.facts(b) {
            by_controller.entry(f.controller).or_default().push(b);
        }
    }
    for &p in by_controller.keys() {
        if !order.contains(&p) {
            order.push(p);
        }
    }
    // CR 510.1: the attackers first (with the active player's own blockers, one player's turn).
    let mut first: Vec<(ObjectId, Role)> = attackers
        .intersection(parts)
        .map(|&a| (a, Role::Attacker))
        .collect();
    // CR 702.19b: a forced assignment to a shared blocker counts even when its
    // source sorts after the trampler. Settle fixed assignments before divisions.
    first.sort_by_key(|&(id, role)| {
        matches!(plan(host, id, role, &Assignment::new()), Plan::Ask { .. })
    });
    let mut out = Vec::new();
    for (i, p) in order.into_iter().enumerate() {
        let mine: Vec<(ObjectId, Role)> = by_controller
            .remove(&p)
            .unwrap_or_default()
            .into_iter()
            .map(|b| (b, Role::Blocker))
            .collect();
        if i == 0 {
            first.extend(mine);
            out.push(std::mem::take(&mut first));
        } else if !mine.is_empty() {
            out.push(mine);
        }
    }
    out
}

/// The default answer of a request: the minimums, the remainder to the first recipient.
fn default_division(total: u64, recipients: &[(DamageTarget, u64)]) -> Vec<(DamageTarget, u64)> {
    let floors = recipients
        .iter()
        .fold(0u64, |acc, (_, m)| acc.saturating_add(*m));
    let mut out: Vec<(DamageTarget, u64)> = recipients.to_vec();
    if let Some(first) = out.first_mut() {
        first.1 = first.1.saturating_add(total.saturating_sub(floors));
    }
    out
}

fn procedure_error(msg: &str) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!("combat_damage_step: {msg}")))
}

/// Asks the `DIVIDE_VALUE` request of one creature (REQ-NET-003; CR 510.1c-d, 702.19b-c,
/// 702.22j-k) and returns the division in recipient order.
fn ask_division(
    ctx: &mut ChoiceContext<'_>,
    creature: ObjectId,
    chooser: PlayerId,
    total: u64,
    recipients: &[(DamageTarget, u64)],
    cr: &str,
) -> Result<Vec<(DamageTarget, u64)>, Interrupt> {
    let n = u64::try_from(recipients.len()).unwrap_or(u64::MAX);
    let spec = ChoiceSpec::new(
        PlayerSelectorAST::Ref(ReferenceAST::Controller),
        ChoiceKind::Division,
    );
    let resolved = ResolvedChoice {
        chooser,
        candidates: ResolvedCandidates::None,
        min: n,
        max: n,
        reveal_to: Vec::new(),
        division: Some(ResolvedDivision {
            total,
            recipients: recipients.iter().map(|&(t, m)| (to_choice(t), m)).collect(),
        }),
        default: None,
        reason: ChoiceReason {
            cr: cr.to_owned(),
            source: Some(creature),
        },
    };
    let Generated::Ask(request) = generate_request(ctx.next_request_id(), &spec, resolved)? else {
        return Err(procedure_error("a combat damage division is never random"));
    };
    let ChoiceResponse::SubmitDivision { assignments } = ctx.ask(request)? else {
        return Err(procedure_error("expected a division"));
    };
    let mut out = Vec::with_capacity(recipients.len());
    let mut sum = 0u64;
    for &(t, _) in recipients {
        let amount = assignments
            .iter()
            .find(|(c, _)| *c == to_choice(t))
            .map_or(0, |(_, a)| *a);
        sum = sum.saturating_add(amount);
        out.push((t, amount));
    }
    if sum != total {
        return Err(procedure_error("the division does not match the total"));
    }
    Ok(out)
}

/// Runs one combat damage step (REQ-TURN-002, REQ-NET-003; CR 510.1, 510.1e, 510.2, 802.5,
/// 734.1): assignment by the active player then each defending player in order, validation of
/// each player's whole assignment with rollback and redo, then dealing everything at once.
///
/// The assigning creatures are [`participants`]`(state, start, step)`. Nothing in the state
/// changes before the single [`DamageState::deal_combat_damage`] call (none when nothing is
/// assigned), so a rejected assignment needs no rollback and no checkpoint is taken.
///
/// # Errors
/// [`Interrupt::Pending`] when a player must answer a `DIVIDE_VALUE` request (propagate it;
/// nothing has changed, the run is replay-safe: re-running with the recorded answers gives the
/// same result), and [`Interrupt::Error`] for a protocol error.
pub fn combat_damage_step<S: DamageState>(
    txn: &mut Transactions<S>,
    ctx: &mut ChoiceContext<'_>,
    start: &DamageStart,
    step: DamageStep,
) -> Result<DamageOutcome, Interrupt> {
    let host: &dyn DamageHost = txn.state();
    let parts = participants(host, start, step);
    let mut assignment = Assignment::new();
    for group in groups(host, &parts) {
        let mut attempt = 0u32;
        loop {
            attempt = attempt.saturating_add(1);
            let fallback = attempt > MAX_ASSIGNMENT_ATTEMPTS;
            // CR 510.1e, 734.1: each attempt starts from the moment before this player began.
            let mut trial = assignment.clone();
            for &(c, role) in &group {
                let pairs = match plan(host, c, role, &trial) {
                    Plan::Nothing => continue,
                    Plan::Fixed(pairs) => pairs,
                    Plan::Ask {
                        total, recipients, ..
                    } if fallback => default_division(total, &recipients),
                    Plan::Ask {
                        chooser,
                        total,
                        recipients,
                        cr,
                    } => ask_division(ctx, c, chooser, total, &recipients, cr)?,
                };
                trial.entry(c).or_default().extend(pairs);
            }
            // CR 510.1e: the whole assignment, not one creature's.
            if fallback || check_assignment(host, &trial).is_ok() {
                assignment = trial;
                break;
            }
        }
    }
    // CR 510.2, 120.8: every non-zero damage, merged per (source, target), sorted.
    let mut merged: BTreeMap<(ObjectId, DamageTarget), u64> = BTreeMap::new();
    for (&source, pairs) in &assignment {
        for &(target, amount) in pairs {
            if amount > 0 {
                let e = merged.entry((source, target)).or_insert(0);
                *e = e.saturating_add(amount);
            }
        }
    }
    let dealt: Vec<CombatDamage> = merged
        .into_iter()
        .map(|((source, target), amount)| CombatDamage {
            source,
            target,
            amount,
        })
        .collect();
    if !dealt.is_empty() {
        // CR 510.2: simultaneously, as one batch.
        txn.state_mut().deal_combat_damage(&dealt);
    }
    Ok(DamageOutcome { dealt })
}

/// Removes every creature, battle and luminary from combat (REQ-TURN-002; CR 511.3).
pub fn end_combat(permanents: &mut Permanents) {
    // CR 511.3.
    permanents.clear_all_combat();
}

#[cfg(test)]
mod unit_tests {
    //! Unit tests of the combat damage step (REQ-TURN-002, REQ-NET-003; CR 510.1a-e, 510.2,
    //! 510.4, 511.3, 702.2c, 702.4c-d, 702.7c, 702.19b-f, 702.22j-k, 802.5, 120.6). Synthetic
    //! creatures (plain ids and numbers) on a test host (R5: no card data).

    use std::collections::{BTreeMap, BTreeSet};

    use fineprint_base::hash::{Digest, leaf_digest};
    use fineprint_base::ids::{ObjectId, PlayerId};

    use super::*;
    use crate::choice::{
        ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, PendingChoiceRequest, Status,
    };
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

    fn pl(n: u64) -> DamageTarget {
        DamageTarget::Player(p(n))
    }

    fn ob(n: u64) -> DamageTarget {
        DamageTarget::Object(o(n))
    }

    fn ids(list: &[u64]) -> BTreeSet<ObjectId> {
        list.iter().map(|&n| o(n)).collect()
    }

    /// A vanilla creature controlled by player `c`.
    fn cr(c: u64, power: i64, toughness: i64) -> CombatantFacts {
        CombatantFacts {
            controller: p(c),
            power,
            toughness,
            marked_damage: 0,
            first_strike: false,
            double_strike: false,
            deathtouch: false,
            trample: Trample::None,
        }
    }

    fn fs(mut f: CombatantFacts) -> CombatantFacts {
        f.first_strike = true;
        f
    }

    fn ds(mut f: CombatantFacts) -> CombatantFacts {
        f.double_strike = true;
        f
    }

    fn tr(mut f: CombatantFacts) -> CombatantFacts {
        f.trample = Trample::Trample;
        f
    }

    fn tpw(mut f: CombatantFacts) -> CombatantFacts {
        f.trample = Trample::OverLuminaries;
        f
    }

    fn dt(mut f: CombatantFacts) -> CombatantFacts {
        f.deathtouch = true;
        f
    }

    fn marked(mut f: CombatantFacts, m: u64) -> CombatantFacts {
        f.marked_damage = m;
        f
    }

    /// The test host: player 1 is active, players 2 (and 3) defend.
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct H {
        active: PlayerId,
        defenders: Vec<PlayerId>,
        facts: BTreeMap<ObjectId, CombatantFacts>,
        attacked: BTreeMap<ObjectId, Attacked>,
        blocked: BTreeSet<ObjectId>,
        /// blocker -> the attackers it blocks.
        blocks: BTreeMap<ObjectId, Vec<ObjectId>>,
        banding: BTreeMap<ObjectId, PlayerId>,
        banding_blockers: BTreeSet<ObjectId>,
        /// List every attacker and blocker twice (duplicates must collapse).
        duplicate_lists: bool,
        dealt: Vec<Vec<CombatDamage>>,
    }

    impl H {
        fn new() -> H {
            H {
                active: p(1),
                defenders: vec![p(2)],
                facts: BTreeMap::new(),
                attacked: BTreeMap::new(),
                blocked: BTreeSet::new(),
                blocks: BTreeMap::new(),
                banding: BTreeMap::new(),
                banding_blockers: BTreeSet::new(),
                duplicate_lists: false,
                dealt: Vec::new(),
            }
        }

        /// An attacker attacking player 2.
        fn att(self, id: u64, f: CombatantFacts) -> H {
            self.att_at(id, f, Attacked::Player(p(2)))
        }

        fn att_at(mut self, id: u64, f: CombatantFacts, at: Attacked) -> H {
            self.facts.insert(o(id), f);
            self.attacked.insert(o(id), at);
            self
        }

        /// A blocker blocking `attackers` (each becomes blocked, CR 509.1h).
        fn blk(mut self, id: u64, f: CombatantFacts, attackers: &[u64]) -> H {
            self.facts.insert(o(id), f);
            self.blocks
                .insert(o(id), attackers.iter().map(|&a| o(a)).collect());
            for &a in attackers {
                self.blocked.insert(o(a));
            }
            self
        }

        /// The creature leaves the battlefield (and combat).
        fn gone(mut self, id: u64) -> H {
            self.facts.remove(&o(id));
            self.blocks.remove(&o(id));
            self.attacked.remove(&o(id));
            self
        }

        fn set(mut self, id: u64, f: impl Fn(CombatantFacts) -> CombatantFacts) -> H {
            let old = self.facts[&o(id)];
            self.facts.insert(o(id), f(old));
            self
        }
    }

    impl DamageHost for H {
        fn active_player(&self) -> PlayerId {
            self.active
        }

        fn defending_players(&self) -> Vec<PlayerId> {
            self.defenders.clone()
        }

        fn attackers(&self) -> Vec<ObjectId> {
            let mut v: Vec<ObjectId> = self.attacked.keys().rev().copied().collect();
            if self.duplicate_lists {
                v.extend(v.clone());
            }
            v
        }

        fn blockers(&self) -> Vec<ObjectId> {
            let mut v: Vec<ObjectId> = self.blocks.keys().rev().copied().collect();
            if self.duplicate_lists {
                v.extend(v.clone());
            }
            v
        }

        fn facts(&self, creature: ObjectId) -> Option<CombatantFacts> {
            self.facts.get(&creature).copied()
        }

        fn attacked(&self, attacker: ObjectId) -> Attacked {
            self.attacked
                .get(&attacker)
                .copied()
                .unwrap_or(Attacked::Nothing)
        }

        fn is_blocked(&self, attacker: ObjectId) -> bool {
            self.blocked.contains(&attacker)
        }

        fn blockers_of(&self, attacker: ObjectId) -> BTreeSet<ObjectId> {
            self.blocks
                .iter()
                .filter(|(b, v)| v.contains(&attacker) && self.facts.contains_key(b))
                .map(|(b, _)| *b)
                .collect()
        }

        fn blocking(&self, blocker: ObjectId) -> BTreeSet<ObjectId> {
            self.blocks
                .get(&blocker)
                .map(|v| {
                    v.iter()
                        .copied()
                        .filter(|a| self.attacked.contains_key(a))
                        .collect()
                })
                .unwrap_or_default()
        }

        fn banding_chooser(&self, attacker: ObjectId) -> Option<PlayerId> {
            self.banding.get(&attacker).copied()
        }

        fn blocks_banding(&self, blocker: ObjectId) -> bool {
            self.banding_blockers.contains(&blocker)
        }
    }

    impl Transactional for H {
        fn state_hash(&self) -> Digest {
            leaf_digest(format!("{self:?}").as_bytes())
        }

        fn priority_player(&self) -> Option<PlayerId> {
            Some(self.active)
        }

        fn carry_durable(restored: H, _before: &H, _after: &H) -> H {
            restored
        }
    }

    impl DamageState for H {
        fn deal_combat_damage(&mut self, damage: &[CombatDamage]) {
            self.dealt.push(damage.to_vec());
        }
    }

    type Procedure =
        Box<dyn Fn(&mut H, &mut ChoiceContext<'_>) -> Result<DamageOutcome, Interrupt>>;

    type Session = ChoiceSession<H, DamageOutcome, Procedure>;

    fn session(
        h: &H,
        start: &DamageStart,
        step: DamageStep,
        answers: &[ChoiceResponse],
    ) -> Session {
        let start = start.clone();
        let procedure: Procedure = Box::new(move |s: &mut H, ctx: &mut ChoiceContext<'_>| {
            let mut txn = Transactions::new(s.clone());
            let out = combat_damage_step(&mut txn, ctx, &start, step)?;
            *s = txn.into_state().expect("no open transaction");
            Ok(out)
        });
        ChoiceSession::replay(h.clone(), procedure, answers).expect("session")
    }

    /// The request pending after `answers` (one step, `Only` unless the host has first strike).
    fn pending(h: &H, answers: &[ChoiceResponse]) -> PendingChoiceRequest {
        let start = begin_damage(h);
        let step = if start.two_steps {
            DamageStep::First
        } else {
            DamageStep::Only
        };
        session(h, &start, step, answers)
            .pending()
            .expect("a pending request")
            .clone()
    }

    /// The finished step after `answers`.
    fn done_step(
        h: &H,
        start: &DamageStart,
        step: DamageStep,
        answers: &[ChoiceResponse],
    ) -> (H, DamageOutcome) {
        let s = session(h, start, step, answers);
        let Status::Done { state, output } = s.status() else {
            panic!("still pending: {:?}", s.pending());
        };
        (state.clone(), output.clone())
    }

    fn done(h: &H, answers: &[ChoiceResponse]) -> (H, DamageOutcome) {
        done_step(h, &begin_damage(h), DamageStep::Only, answers)
    }

    fn division(req: &PendingChoiceRequest) -> (u64, Vec<(ChoiceTarget, u64)>) {
        match &req.payload {
            ChoicePayload::DivideValue { total, recipients } => (*total, recipients.clone()),
            other => panic!("not a division: {other:?}"),
        }
    }

    fn ct(t: DamageTarget) -> ChoiceTarget {
        to_choice(t)
    }

    fn mins(list: &[(DamageTarget, u64)]) -> Vec<(ChoiceTarget, u64)> {
        list.iter().map(|&(t, m)| (ct(t), m)).collect()
    }

    fn div(list: &[(DamageTarget, u64)]) -> ChoiceResponse {
        ChoiceResponse::SubmitDivision {
            assignments: mins(list),
        }
    }

    fn dmg(source: u64, target: DamageTarget, amount: u64) -> CombatDamage {
        CombatDamage {
            source: o(source),
            target,
            amount,
        }
    }

    // -----------------------------------------------------------------------------------------
    // First strike and double strike (CR 510.4, 702.7c, 702.4c-d)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_one_step_without_first_strike() {
        // REQ-TURN-002; CR 510.4: no first or double strike as the step begins: one step with
        // every attacker and blocker on the battlefield.
        let h = H::new()
            .att(1, cr(1, 2, 2))
            .att(2, cr(1, 1, 1))
            .blk(11, cr(2, 1, 1), &[1]);
        let start = begin_damage(&h);
        assert!(!start.two_steps);
        assert!(start.first_or_double_at_start.is_empty());
        assert_eq!(participants(&h, &start, DamageStep::Only), ids(&[1, 2, 11]));
        assert!(participants(&h, &start, DamageStep::First).is_empty());
        // A creature that gains first strike after the step began does not create a first step.
        let later = h.clone().set(2, fs);
        assert!(participants(&later, &start, DamageStep::First).is_empty());
        // A creature that left the battlefield assigns nothing.
        let gone = h.gone(2);
        assert_eq!(participants(&gone, &start, DamageStep::Only), ids(&[1, 11]));
    }

    #[test]
    fn req_turn_002_two_steps_membership() {
        // REQ-TURN-002; CR 510.4: first step = first strike or double strike at the start;
        // second step = those without either at the start plus those with double strike now.
        let h = H::new()
            .att(1, fs(cr(1, 2, 2)))
            .att(2, ds(cr(1, 2, 2)))
            .att(3, cr(1, 2, 2))
            .blk(11, fs(cr(2, 1, 1)), &[3])
            .blk(12, cr(2, 1, 1), &[1]);
        let start = begin_damage(&h);
        assert!(start.two_steps);
        assert_eq!(start.first_or_double_at_start, ids(&[1, 2, 11]));
        assert_eq!(
            participants(&h, &start, DamageStep::First),
            ids(&[1, 2, 11])
        );
        assert_eq!(
            participants(&h, &start, DamageStep::Second),
            ids(&[2, 3, 12])
        );
    }

    #[test]
    fn req_turn_002_double_strike_gained_or_lost_between_steps() {
        // REQ-TURN-002 (acceptance: double strike gained mid-combat); CR 510.4, 702.4c, 702.4d,
        // 702.7c.
        let h = H::new()
            .att(1, fs(cr(1, 2, 2)))
            .att(2, ds(cr(1, 2, 2)))
            .att(3, cr(1, 2, 2));
        let start = begin_damage(&h);
        // CR 702.4d: a first striker that gains double strike assigns in the second step.
        let gained = h.clone().set(1, ds);
        assert!(participants(&gained, &start, DamageStep::Second).contains(&o(1)));
        // CR 702.4c: a double striker that loses double strike does not.
        let lost = h.clone().set(2, |mut f| {
            f.double_strike = false;
            f
        });
        assert!(!participants(&lost, &start, DamageStep::Second).contains(&o(2)));
        // CR 702.7c: a creature with neither at the start that gains first strike or double
        // strike still assigns in the second step (and never in the first).
        let gained_fs = h.clone().set(3, fs);
        assert!(participants(&gained_fs, &start, DamageStep::Second).contains(&o(3)));
        assert!(!participants(&gained_fs, &start, DamageStep::First).contains(&o(3)));
        let gained_ds = h.clone().set(3, ds);
        assert!(participants(&gained_ds, &start, DamageStep::Second).contains(&o(3)));
        // CR 702.7c: removing first strike after the first step does not let it assign again.
        let lost_fs = h.set(1, |mut f| {
            f.first_strike = false;
            f
        });
        assert!(!participants(&lost_fs, &start, DamageStep::Second).contains(&o(1)));
    }

    #[test]
    fn req_turn_002_first_striker_that_dealt_nothing_skips_second_step() {
        // REQ-TURN-002; CR 510.4, 510.1c (decision D1): a first striker whose only blocker was
        // removed deals nothing in the first step and still does not assign in the second.
        let h = H::new()
            .att(1, fs(cr(1, 3, 3)))
            .att(2, cr(1, 2, 2))
            .blk(11, cr(2, 1, 1), &[1]);
        let start = begin_damage(&h);
        let removed = h.gone(11);
        let (after_first, first) = done_step(&removed, &start, DamageStep::First, &[]);
        assert!(
            first.dealt.is_empty(),
            "blocked, no blocker left, no trample"
        );
        assert!(after_first.dealt.is_empty(), "the host is not called");
        assert_eq!(
            participants(&after_first, &start, DamageStep::Second),
            ids(&[2])
        );
        let (_, second) = done_step(&after_first, &start, DamageStep::Second, &[]);
        assert_eq!(second.dealt, vec![dmg(2, pl(2), 2)]);
    }

    // -----------------------------------------------------------------------------------------
    // lethal_floor (CR 702.19b, 120.6, 702.2c)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_req_net_003_lethal_floor() {
        // REQ-TURN-002, REQ-NET-003; CR 702.19b, 120.6, 702.2c.
        assert_eq!(lethal_floor(4, 0, 0, false), 4);
        assert_eq!(lethal_floor(4, 1, 0, false), 3, "marked damage counts");
        assert_eq!(lethal_floor(4, 1, 2, false), 1, "other assignments count");
        assert_eq!(lethal_floor(4, 2, 2, false), 0, "already lethal");
        assert_eq!(lethal_floor(4, 9, 0, false), 0);
        assert_eq!(lethal_floor(4, 0, 0, true), 1, "deathtouch");
        assert_eq!(lethal_floor(4, 3, 0, true), 1);
        assert_eq!(lethal_floor(4, 4, 0, true), 0, "deathtouch, already lethal");
        assert_eq!(lethal_floor(0, 0, 0, false), 0, "toughness 0");
        assert_eq!(lethal_floor(-3, 0, 0, true), 0, "negative toughness");
        assert_eq!(lethal_floor(i64::MAX, u64::MAX, u64::MAX, false), 0);
        assert_eq!(lethal_floor(i64::MAX, 0, 0, false), i64::MAX as u64);
        assert_eq!(lethal_floor(i64::MIN, 0, 0, false), 0);
    }

    // -----------------------------------------------------------------------------------------
    // Assignment (CR 510.1a-d)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_unblocked_and_single_blocker_need_no_request() {
        // REQ-TURN-002; CR 510.1a-d, 510.2: unblocked attackers damage what they attack, one
        // blocker takes everything, a 0-power creature assigns nothing; one batch.
        let h = H::new()
            .att(1, cr(1, 3, 3))
            .att_at(
                2,
                cr(1, 2, 2),
                Attacked::Luminary {
                    id: o(50),
                    loyalty: 4,
                    controller: p(2),
                },
            )
            .att_at(3, cr(1, 1, 1), Attacked::Battle { id: o(60) })
            .att_at(4, cr(1, 5, 5), Attacked::Nothing)
            .att_at(
                5,
                cr(1, 5, 5),
                Attacked::RemovedLuminary {
                    defending_player: p(2),
                },
            )
            .att(6, cr(1, 4, 4))
            .att(7, cr(1, 0, 4))
            .blk(11, cr(2, 2, 2), &[6])
            .blk(12, cr(2, -1, 2), &[3]);
        let (state, out) = done(&h, &[]);
        let expected = vec![
            dmg(1, pl(2), 3),
            dmg(2, ob(50), 2),
            dmg(6, ob(11), 4),
            dmg(11, ob(6), 2),
        ];
        // Attacker 3 is blocked by 12 (power -1, assigns nothing) so 3 damages 12.
        let mut expected = expected;
        expected.push(dmg(3, ob(12), 1));
        expected.sort();
        assert_eq!(out.dealt, expected);
        assert_eq!(state.dealt, vec![expected], "exactly one batch (CR 510.2)");
    }

    #[test]
    fn req_turn_002_battle_unblocked_and_nothing_dealt_skips_host() {
        // REQ-TURN-002; CR 510.1b, 120.8: an unblocked attacker on a battle damages the battle;
        // an empty step never calls the host.
        let h = H::new().att_at(1, cr(1, 2, 2), Attacked::Battle { id: o(60) });
        assert_eq!(done(&h, &[]).1.dealt, vec![dmg(1, ob(60), 2)]);
        let empty = H::new().att_at(1, cr(1, 2, 2), Attacked::Nothing);
        let (state, out) = done(&empty, &[]);
        assert!(out.dealt.is_empty());
        assert!(state.dealt.is_empty());
    }

    #[test]
    fn req_turn_002_free_division_among_blockers() {
        // REQ-TURN-002, REQ-NET-003; CR 510.1c (decision D3): two blockers, minimum 0 each, the
        // attacker's controller chooses; 0 to one blocker is legal.
        let h = H::new()
            .att(1, cr(1, 4, 4))
            .blk(11, cr(2, 1, 1), &[1])
            .blk(12, cr(2, 1, 5), &[1]);
        let req = pending(&h, &[]);
        assert_eq!(req.chooser, p(1));
        assert_eq!(req.reason.cr, "CR 510.1c");
        assert_eq!(req.reason.source, Some(o(1)));
        assert_eq!(division(&req), (4, mins(&[(ob(11), 0), (ob(12), 0)])));
        let (_, out) = done(&h, &[div(&[(ob(11), 0), (ob(12), 4)])]);
        assert_eq!(
            out.dealt,
            vec![dmg(1, ob(12), 4), dmg(11, ob(1), 1), dmg(12, ob(1), 1)]
        );
    }

    #[test]
    fn req_turn_002_blocker_divides_among_attackers() {
        // REQ-TURN-002; CR 510.1d, 702.19a: a blocker blocking two attackers divides freely
        // (minimums 0); its own trample has no effect.
        let h = H::new()
            .att(1, cr(1, 1, 1))
            .att(2, cr(1, 1, 3))
            .blk(11, tr(cr(2, 3, 3)), &[1, 2]);
        let req = pending(&h, &[]);
        assert_eq!(req.chooser, p(2));
        assert_eq!(req.reason.cr, "CR 510.1d");
        assert_eq!(division(&req), (3, mins(&[(ob(1), 0), (ob(2), 0)])));
        let (_, out) = done(&h, &[div(&[(ob(1), 1), (ob(2), 2)])]);
        assert_eq!(
            out.dealt,
            vec![
                dmg(1, ob(11), 1),
                dmg(2, ob(11), 1),
                dmg(11, ob(1), 1),
                dmg(11, ob(2), 2)
            ]
        );
    }

    // -----------------------------------------------------------------------------------------
    // Trample (CR 702.19b-f, 702.2c)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_req_net_003_trample_floors_two_and_three_blockers() {
        // REQ-TURN-002, REQ-NET-003 (acceptance: trample floors with multiple blockers); CR
        // 702.19b, 120.6: blockers ascending then the player; floors count marked damage.
        let h = H::new()
            .att(1, tr(cr(1, 7, 7)))
            .blk(11, cr(2, 0, 2), &[1])
            .blk(12, marked(cr(2, 0, 3), 1), &[1]);
        let req = pending(&h, &[]);
        assert_eq!(req.reason.cr, "CR 702.19b");
        assert_eq!(
            division(&req),
            (7, mins(&[(ob(11), 2), (ob(12), 2), (pl(2), 0)]))
        );
        // The default meets the floors, remainder to the first blocker.
        assert_eq!(
            req.default_on_timeout,
            div(&[(ob(11), 5), (ob(12), 2), (pl(2), 0)])
        );
        let (_, out) = done(&h, &[div(&[(ob(11), 2), (ob(12), 2), (pl(2), 3)])]);
        assert_eq!(
            out.dealt,
            vec![dmg(1, pl(2), 3), dmg(1, ob(11), 2), dmg(1, ob(12), 2)]
        );
        // Three blockers, one at toughness 0 and one already lethal: floors 0.
        let three = H::new()
            .att(1, tr(cr(1, 6, 6)))
            .blk(11, cr(2, 0, 2), &[1])
            .blk(12, cr(2, 0, 0), &[1])
            .blk(13, marked(cr(2, 0, 2), 2), &[1]);
        assert_eq!(
            division(&pending(&three, &[])),
            (
                6,
                mins(&[(ob(11), 2), (ob(12), 0), (ob(13), 0), (pl(2), 0)])
            )
        );
    }

    #[test]
    fn req_turn_002_req_net_003_trample_with_deathtouch() {
        // REQ-TURN-002, REQ-NET-003 (acceptance: deathtouch); CR 702.2c, 702.19b: 1 is lethal.
        let h = H::new()
            .att(1, dt(tr(cr(1, 5, 5))))
            .blk(11, cr(2, 0, 4), &[1])
            .blk(12, cr(2, 0, 6), &[1])
            .blk(13, marked(cr(2, 0, 2), 2), &[1]);
        let req = pending(&h, &[]);
        assert_eq!(
            division(&req),
            (
                5,
                mins(&[(ob(11), 1), (ob(12), 1), (ob(13), 0), (pl(2), 0)])
            )
        );
        let answer = div(&[(ob(11), 1), (ob(12), 1), (ob(13), 0), (pl(2), 3)]);
        let (_, out) = done(&h, &[answer]);
        assert!(out.dealt.contains(&dmg(1, pl(2), 3)));
    }

    #[test]
    fn req_turn_002_req_net_003_trample_counts_earlier_assignment() {
        // REQ-TURN-002, REQ-NET-003; CR 702.19b (decision D6): attacker 1 assigns 2 to the
        // shared 3-toughness blocker 11 first, so trampler 2's floor on 11 is 1.
        let h = H::new()
            .att(1, cr(1, 2, 2))
            .att(2, tr(cr(1, 5, 5)))
            .blk(11, cr(2, 0, 3), &[1, 2])
            .blk(12, cr(2, 0, 2), &[2]);
        let req = pending(&h, &[]);
        assert_eq!(req.reason.source, Some(o(2)));
        assert_eq!(
            division(&req),
            (5, mins(&[(ob(11), 1), (ob(12), 2), (pl(2), 0)]))
        );
        // The whole check counts attacker 1's damage too.
        let mut a = Assignment::new();
        a.insert(o(1), vec![(ob(11), 2)]);
        a.insert(o(2), vec![(ob(11), 1), (ob(12), 2), (pl(2), 2)]);
        assert_eq!(check_assignment(&h, &a), Ok(()));
        a.remove(&o(1));
        assert_eq!(
            check_assignment(&h, &a),
            Err(DamageIllegal::TrampleFloorNotMet(o(2)))
        );
    }

    #[test]
    fn req_turn_002_trample_below_floors_and_redo() {
        // REQ-TURN-002, REQ-NET-003; CR 702.19b last sentence, 510.1e, 734.1 (decision D8): the
        // floors (2 + 2) exceed the power 3, so every minimum is 0; damage to the player is then
        // illegal and the assignment is asked again with a new request id.
        let h = H::new()
            .att(1, tr(cr(1, 3, 3)))
            .blk(11, cr(2, 0, 2), &[1])
            .blk(12, cr(2, 0, 2), &[1]);
        let first = pending(&h, &[]);
        assert_eq!(
            division(&first),
            (3, mins(&[(ob(11), 0), (ob(12), 0), (pl(2), 0)]))
        );
        let bad = div(&[(ob(11), 1), (ob(12), 1), (pl(2), 1)]);
        let second = pending(&h, std::slice::from_ref(&bad));
        assert_ne!(second.request_id, first.request_id, "a new request");
        assert_eq!(division(&second), division(&first));
        let good = div(&[(ob(11), 2), (ob(12), 1), (pl(2), 0)]);
        let (state, out) = done(&h, &[bad.clone(), good]);
        assert_eq!(out.dealt, vec![dmg(1, ob(11), 2), dmg(1, ob(12), 1)]);
        assert_eq!(state.dealt.len(), 1);
        // Past the cap, the default answer is taken (decision D9).
        let answers = vec![bad; MAX_ASSIGNMENT_ATTEMPTS as usize];
        let (_, out) = done(&h, &answers);
        assert_eq!(out.dealt, vec![dmg(1, ob(11), 3)]);
    }

    #[test]
    fn req_turn_002_trample_no_blockers_left() {
        // REQ-TURN-002; CR 702.19d, 510.1c: a blocked trampler whose blockers are gone assigns
        // everything to the player (no request); a blocked non-trampler assigns nothing.
        let h = H::new()
            .att(1, tr(cr(1, 4, 4)))
            .att(2, cr(1, 3, 3))
            .blk(11, cr(2, 0, 2), &[1, 2])
            .gone(11);
        assert!(h.blocked.contains(&o(1)) && h.blocked.contains(&o(2)));
        let (_, out) = done(&h, &[]);
        assert_eq!(out.dealt, vec![dmg(1, pl(2), 4)]);
        // Trample attacking a luminary: everything to the luminary.
        let pw = H::new()
            .att_at(
                1,
                tr(cr(1, 4, 4)),
                Attacked::Luminary {
                    id: o(50),
                    loyalty: 2,
                    controller: p(2),
                },
            )
            .blk(11, cr(2, 0, 2), &[1])
            .gone(11);
        assert_eq!(done(&pw, &[]).1.dealt, vec![dmg(1, ob(50), 4)]);
    }

    #[test]
    fn req_turn_002_req_net_003_trample_over_luminaries() {
        // REQ-TURN-002, REQ-NET-003; CR 702.19c: blockers, then the luminary with its
        // loyalty as minimum, then its controller.
        let at = Attacked::Luminary {
            id: o(50),
            loyalty: 3,
            controller: p(2),
        };
        let clear = H::new().att_at(1, tpw(cr(1, 6, 6)), at);
        assert_eq!(
            division(&pending(&clear, &[])),
            (6, mins(&[(ob(50), 3), (pl(2), 0)]))
        );
        let h = H::new()
            .att_at(1, tpw(cr(1, 6, 6)), at)
            .blk(11, cr(2, 0, 2), &[1]);
        let req = pending(&h, &[]);
        assert_eq!(req.reason.cr, "CR 702.19c");
        assert_eq!(
            division(&req),
            (6, mins(&[(ob(11), 2), (ob(50), 3), (pl(2), 0)]))
        );
        let (_, out) = done(&h, &[div(&[(ob(11), 2), (ob(50), 3), (pl(2), 1)])]);
        assert!(out.dealt.contains(&dmg(1, pl(2), 1)));
        // No blockers left (CR 702.19d): luminary (minimum loyalty) and controller.
        let none = h.clone().gone(11);
        assert_eq!(
            division(&pending(&none, &[])),
            (6, mins(&[(ob(50), 3), (pl(2), 0)]))
        );
        // Power below the floors: minimums 0; damage to the controller without the loyalty is
        // illegal (CR 702.19c).
        let small = H::new()
            .att_at(1, tpw(cr(1, 4, 4)), at)
            .blk(11, cr(2, 0, 2), &[1]);
        assert_eq!(
            division(&pending(&small, &[])),
            (4, mins(&[(ob(11), 0), (ob(50), 0), (pl(2), 0)]))
        );
        let mut a = Assignment::new();
        a.insert(o(1), vec![(ob(11), 2), (ob(50), 0), (pl(2), 2)]);
        assert_eq!(
            check_assignment(&small, &a),
            Err(DamageIllegal::TrampleFloorNotMet(o(1)))
        );
        a.insert(o(1), vec![(ob(11), 2), (ob(50), 2), (pl(2), 0)]);
        assert_eq!(check_assignment(&small, &a), Ok(()));
        // Plain trample on a luminary never reaches the controller (CR 702.19b, 702.19f).
        let plain = H::new()
            .att_at(1, tr(cr(1, 6, 6)), at)
            .blk(11, cr(2, 0, 2), &[1]);
        assert_eq!(
            division(&pending(&plain, &[])),
            (6, mins(&[(ob(11), 2), (ob(50), 0)]))
        );
    }

    #[test]
    fn req_turn_002_removed_luminary_trample_variants() {
        // REQ-TURN-002; CR 702.19e, 702.19f, 506.4c.
        let at = Attacked::RemovedLuminary {
            defending_player: p(2),
        };
        // CR 702.19e: over luminaries, blocked: the defending player after lethal.
        let over = H::new()
            .att_at(1, tpw(cr(1, 5, 5)), at)
            .blk(11, cr(2, 0, 2), &[1]);
        assert_eq!(
            division(&pending(&over, &[])),
            (5, mins(&[(ob(11), 2), (pl(2), 0)]))
        );
        // CR 702.19e: no blocking creatures: everything to the defending player.
        let unblocked = H::new().att_at(1, tpw(cr(1, 5, 5)), at);
        assert_eq!(done(&unblocked, &[]).1.dealt, vec![dmg(1, pl(2), 5)]);
        let gone = over.gone(11);
        assert_eq!(done(&gone, &[]).1.dealt, vec![dmg(1, pl(2), 5)]);
        // CR 702.19f: plain trample: only the blocker; unblocked: nothing.
        let plain = H::new()
            .att_at(1, tr(cr(1, 5, 5)), at)
            .blk(11, cr(2, 0, 2), &[1]);
        assert_eq!(done(&plain, &[]).1.dealt, vec![dmg(1, ob(11), 5)]);
        let plain_unblocked = H::new().att_at(1, tr(cr(1, 5, 5)), at);
        assert!(done(&plain_unblocked, &[]).1.dealt.is_empty());
        let mut a = Assignment::new();
        a.insert(o(1), vec![(ob(11), 2), (pl(2), 3)]);
        assert_eq!(
            check_assignment(&plain, &a),
            Err(DamageIllegal::BadRecipientOrTotal(o(1)))
        );
    }

    #[test]
    fn req_turn_002_trample_on_battle_and_on_nothing() {
        // REQ-TURN-002, REQ-NET-003; CR 702.19b, 506.4c: excess to a battle has minimum 0 and
        // stops there; a trampler attacking nothing can assign only to its blockers.
        let battle = H::new()
            .att_at(1, tr(cr(1, 5, 5)), Attacked::Battle { id: o(60) })
            .blk(11, cr(2, 0, 2), &[1]);
        assert_eq!(
            division(&pending(&battle, &[])),
            (5, mins(&[(ob(11), 2), (ob(60), 0)]))
        );
        let nothing = H::new()
            .att_at(1, tr(cr(1, 5, 5)), Attacked::Nothing)
            .blk(11, cr(2, 0, 2), &[1])
            .blk(12, cr(2, 0, 2), &[1]);
        assert_eq!(
            division(&pending(&nothing, &[])),
            (5, mins(&[(ob(11), 2), (ob(12), 2)]))
        );
        let single =
            H::new()
                .att_at(1, tr(cr(1, 5, 5)), Attacked::Nothing)
                .blk(11, cr(2, 0, 2), &[1]);
        assert_eq!(done(&single, &[]).1.dealt, vec![dmg(1, ob(11), 5)]);
    }

    // -----------------------------------------------------------------------------------------
    // Banding and APNAP order (CR 702.22j-k, 802.5)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_banding_choosers() {
        // REQ-TURN-002; CR 702.22j (decision D5): the defending player divides a banded-against
        // attacker's damage among the blockers only, even with trample; CR 702.22k: the active
        // player divides the blocker's damage.
        let mut h = H::new()
            .att(1, tr(cr(1, 6, 6)))
            .att(2, cr(1, 1, 1))
            .att(3, cr(1, 1, 1))
            .blk(11, cr(2, 0, 2), &[1])
            .blk(12, cr(2, 0, 2), &[1])
            .blk(13, cr(2, 2, 2), &[2, 3]);
        h.banding.insert(o(1), p(2));
        h.banding_blockers.insert(o(13));
        let first = pending(&h, &[]);
        assert_eq!(first.chooser, p(2));
        assert_eq!(first.reason.cr, "CR 702.22j");
        assert_eq!(division(&first), (6, mins(&[(ob(11), 0), (ob(12), 0)])));
        let a1 = div(&[(ob(11), 6), (ob(12), 0)]);
        let second = pending(&h, std::slice::from_ref(&a1));
        assert_eq!(second.reason.source, Some(o(13)));
        assert_eq!(second.chooser, p(1));
        assert_eq!(second.reason.cr, "CR 702.22k");
        let (_, out) = done(&h, &[a1, div(&[(ob(2), 2), (ob(3), 0)])]);
        assert!(out.dealt.contains(&dmg(1, ob(11), 6)));
        assert!(out.dealt.contains(&dmg(13, ob(2), 2)));
        // Damage to the player under banding is illegal.
        let mut a = Assignment::new();
        a.insert(o(1), vec![(ob(11), 2), (ob(12), 2), (pl(2), 2)]);
        assert_eq!(
            check_assignment(&h, &a),
            Err(DamageIllegal::BadRecipientOrTotal(o(1)))
        );
    }

    #[test]
    fn req_turn_002_apnap_order_of_blockers() {
        // REQ-TURN-002; CR 510.1, 802.5: attackers first, then blockers by controller in APNAP
        // order (player 3 after player 2 even with lower ids).
        let mut h = H::new()
            .att(1, cr(1, 2, 2))
            .att(2, cr(1, 2, 2))
            .att_at(3, cr(1, 2, 2), Attacked::Player(p(3)))
            .att_at(4, cr(1, 2, 2), Attacked::Player(p(3)))
            .blk(5, cr(3, 2, 2), &[3, 4])
            .blk(11, cr(2, 2, 2), &[1, 2]);
        h.defenders = vec![p(2), p(3)];
        let first = pending(&h, &[]);
        assert_eq!((first.chooser, first.reason.source), (p(2), Some(o(11))));
        let a1 = div(&[(ob(1), 2), (ob(2), 0)]);
        let second = pending(&h, std::slice::from_ref(&a1));
        assert_eq!((second.chooser, second.reason.source), (p(3), Some(o(5))));
        // Reversed turn order: player 3 first.
        let mut rev = h.clone();
        rev.defenders = vec![p(3), p(2)];
        let first = pending(&rev, &[]);
        assert_eq!(first.reason.source, Some(o(5)));
        let (state, _) = done(&h, &[a1, div(&[(ob(3), 1), (ob(4), 1)])]);
        assert_eq!(state.dealt.len(), 1, "one batch for every player's damage");
    }

    // -----------------------------------------------------------------------------------------
    // check_assignment (CR 510.1e)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_check_assignment_rejects() {
        // REQ-TURN-002; CR 510.1a-e.
        let h = H::new()
            .att(1, cr(1, 3, 3))
            .att_at(2, cr(1, 3, 3), Attacked::Nothing)
            .blk(11, cr(2, 1, 1), &[1]);
        let check = |pairs: &[(u64, Vec<(DamageTarget, u64)>)]| {
            let a: Assignment = pairs.iter().map(|(c, v)| (o(*c), v.clone())).collect();
            check_assignment(&h, &a)
        };
        assert_eq!(check(&[(1, vec![(ob(11), 3)])]), Ok(()));
        assert_eq!(check(&[(1, vec![(ob(11), 1), (ob(11), 2)])]), Ok(()));
        assert_eq!(
            check(&[(1, vec![(ob(11), 2)])]),
            Err(DamageIllegal::BadRecipientOrTotal(o(1))),
            "total differs from power"
        );
        assert_eq!(
            check(&[(1, vec![(pl(2), 3)])]),
            Err(DamageIllegal::BadRecipientOrTotal(o(1))),
            "a blocked non-trampler can't damage the player"
        );
        assert_eq!(check(&[(2, vec![])]), Ok(()), "attacking nothing: 0");
        assert_eq!(
            check(&[(2, vec![(pl(2), 3)])]),
            Err(DamageIllegal::BadRecipientOrTotal(o(2)))
        );
        assert_eq!(check(&[(99, vec![(pl(2), 0)])]), Ok(()));
        assert_eq!(
            check(&[(99, vec![(pl(2), 1)])]),
            Err(DamageIllegal::BadRecipientOrTotal(o(99))),
            "not on the battlefield"
        );
        let stray = h.clone().att(3, cr(1, 1, 1)).gone(3);
        let mut a = Assignment::new();
        a.insert(o(3), vec![(pl(2), 1)]);
        assert!(check_assignment(&stray, &a).is_err());
        // A creature that is neither attacking nor blocking.
        let mut bystander = h.clone();
        bystander.facts.insert(o(40), cr(1, 2, 2));
        let mut a = Assignment::new();
        a.insert(o(40), vec![(pl(2), 2)]);
        assert_eq!(
            check_assignment(&bystander, &a),
            Err(DamageIllegal::BadRecipientOrTotal(o(40)))
        );
    }

    #[test]
    fn req_turn_002_attacker_and_blocker_assigns_per_role() {
        // REQ-TURN-002; CR 510.1a (decision D7): a creature both attacking and blocking assigns
        // its power once per role, attacker role first.
        let h = H::new()
            .att(1, cr(1, 2, 2))
            .att(2, cr(1, 3, 3))
            .blk(1, cr(1, 2, 2), &[2]);
        let (_, out) = done(&h, &[]);
        assert_eq!(
            out.dealt,
            vec![dmg(1, pl(2), 2), dmg(1, ob(2), 2), dmg(2, ob(1), 3)]
        );
    }

    // -----------------------------------------------------------------------------------------
    // End of combat (CR 511.3)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_end_combat_clears_everything() {
        // REQ-TURN-002; CR 511.3.
        let mut perms = Permanents::new();
        for id in [1, 2, 11] {
            perms.enter(o(id), p(1), 1).expect("enter");
        }
        perms
            .set_attack(
                o(1),
                PermAttack::Attacking(Some(AttackTarget::Player(p(2)))),
            )
            .expect("attack");
        perms
            .set_attack(o(2), PermAttack::Attacking(None))
            .expect("attack");
        perms.set_blocked(o(1), true).expect("blocked");
        perms.set_blocking(o(11), &[o(1)]).expect("blocking");
        end_combat(&mut perms);
        for id in [1, 2, 11] {
            assert_eq!(
                perms.get(o(id)).expect("held").combat(),
                &crate::permanent::CombatState::default()
            );
        }
    }

    // -----------------------------------------------------------------------------------------
    // Robustness, determinism and properties (R3, R12)
    // -----------------------------------------------------------------------------------------

    #[test]
    fn req_turn_002_no_panic_on_extreme_values() {
        // REQ-TURN-002; R12: extremes, duplicates, missing facts, loyalty 0.
        let mut h = H::new()
            .att(1, tr(cr(1, i64::MAX, i64::MIN)))
            .att_at(
                2,
                tpw(cr(1, i64::MAX, 1)),
                Attacked::Luminary {
                    id: o(50),
                    loyalty: 0,
                    controller: p(2),
                },
            )
            .att(3, cr(1, i64::MIN, i64::MAX))
            .blk(11, marked(cr(2, i64::MAX, i64::MAX), u64::MAX), &[1, 2])
            .blk(12, dt(cr(2, -5, i64::MAX)), &[1, 2])
            .blk(13, cr(2, 1, 1), &[3, 99]);
        h.duplicate_lists = true;
        h.defenders = vec![p(2), p(2), p(1)];
        h.blocked.insert(o(98));
        let start = begin_damage(&h);
        assert!(!start.two_steps);
        let mut s = session(&h, &start, DamageStep::Only, &[]);
        while let Some(req) = s.pending().cloned() {
            s.submit_default(req.request_id).expect("default");
        }
        let Status::Done { state, output: out } = s.status() else {
            panic!("done");
        };
        assert_eq!(state.dealt.len(), 1);
        let mut a = Assignment::new();
        for d in &out.dealt {
            a.entry(d.source).or_default().push((d.target, d.amount));
        }
        assert_eq!(check_assignment(&h, &a), Ok(()));
        assert!(
            out.dealt
                .iter()
                .any(|d| d.source == o(11) && d.amount == i64::MAX as u64)
        );
        // Over-large sums never overflow the check.
        a.entry(o(1)).or_default().push((pl(2), u64::MAX));
        assert!(check_assignment(&h, &a).is_err());
    }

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
            if n == 0 { 0 } else { self.next() % n }
        }

        fn flag(&mut self) -> bool {
            self.below(2) == 1
        }
    }

    fn random_board(rng: &mut Rng) -> H {
        let mut h = H::new();
        let attackers = 1 + rng.below(4);
        for a in 1..=attackers {
            let mut f = cr(1, rng.below(8) as i64 - 1, rng.below(6) as i64 - 1);
            f.marked_damage = rng.below(3);
            f.first_strike = rng.below(4) == 0;
            f.double_strike = rng.below(5) == 0;
            f.deathtouch = rng.below(4) == 0;
            f.trample = match rng.below(3) {
                0 => Trample::None,
                1 => Trample::Trample,
                _ => Trample::OverLuminaries,
            };
            let at = match rng.below(5) {
                0 => Attacked::Player(p(2)),
                1 => Attacked::Luminary {
                    id: o(50),
                    loyalty: rng.below(5),
                    controller: p(2),
                },
                2 => Attacked::Battle { id: o(60) },
                3 => Attacked::Nothing,
                _ => Attacked::RemovedLuminary {
                    defending_player: p(2),
                },
            };
            h = h.att_at(a, f, at);
            if rng.below(4) == 0 {
                h.blocked.insert(o(a));
            }
        }
        for b in 11..11 + rng.below(5) {
            let mut f = cr(2, rng.below(6) as i64 - 1, rng.below(6) as i64 - 1);
            f.marked_damage = rng.below(3);
            f.first_strike = rng.below(5) == 0;
            f.deathtouch = rng.flag();
            let mut list = vec![1 + rng.below(attackers)];
            if rng.flag() {
                list.push(1 + rng.below(attackers));
            }
            h = h.blk(b, f, &list);
        }
        if rng.below(5) == 0 {
            h.banding.insert(o(1), p(2));
        }
        if rng.below(5) == 0 {
            h.banding_blockers.insert(o(11));
        }
        h
    }

    /// A random answer meeting the request's minimums.
    fn random_answer(rng: &mut Rng, req: &PendingChoiceRequest) -> ChoiceResponse {
        let (total, recipients) = division(req);
        let floors: u64 = recipients.iter().map(|(_, m)| m).sum();
        let mut rest = total - floors;
        let mut out = Vec::new();
        for (i, (t, m)) in recipients.iter().enumerate() {
            let share = if i + 1 == recipients.len() {
                rest
            } else {
                rng.below(rest + 1)
            };
            rest -= share;
            out.push((*t, m + share));
        }
        ChoiceResponse::SubmitDivision { assignments: out }
    }

    #[test]
    fn req_turn_002_req_net_003_property_assignment_always_legal_and_deterministic() {
        // REQ-TURN-002, REQ-NET-003; CR 510.1e, 510.2, 510.4; R3: over random boards and random
        // answers meeting the minimums, every step's output passes check_assignment, every
        // source deals exactly its power, the host is called at most once per step, and
        // replaying the same answers gives identical output and state.
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..400 {
            let h = random_board(&mut rng);
            let start = begin_damage(&h);
            let steps: &[DamageStep] = if start.two_steps {
                &[DamageStep::First, DamageStep::Second]
            } else {
                &[DamageStep::Only]
            };
            let mut state = h.clone();
            for &step in steps {
                let mut answers = Vec::new();
                let mut s = session(&state, &start, step, &[]);
                while let Some(req) = s.pending().cloned() {
                    let answer = random_answer(&mut rng, &req);
                    answers.push(answer.clone());
                    s.submit(req.request_id, answer).expect("valid answer");
                }
                let Status::Done {
                    state: after,
                    output,
                } = s.status()
                else {
                    panic!("done");
                };
                let mut a = Assignment::new();
                for d in &output.dealt {
                    assert!(d.amount > 0);
                    a.entry(d.source).or_default().push((d.target, d.amount));
                }
                assert_eq!(check_assignment(&state, &a), Ok(()), "{state:?}");
                let parts = participants(&state, &start, step);
                for (c, pairs) in &a {
                    assert!(parts.contains(c));
                    let sum: u64 = pairs.iter().map(|(_, n)| n).sum();
                    let power = assigns(state.facts[c].power);
                    assert!(sum == power || sum == power * 2, "{c:?}");
                }
                assert!(after.dealt.len() <= state.dealt.len() + 1);
                let (again_state, again) = done_step(&state, &start, step, &answers);
                assert_eq!(&again, output);
                assert_eq!(&again_state, after);
                state = after.clone();
            }
        }
    }
}

#[cfg(test)]
#[path = "damage_tests.rs"]
mod damage_tests;
