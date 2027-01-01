// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The declare-attackers step (REQ-TURN-002; CR 506.2-506.5, 508.1, 734.1): who can attack
//! what, the constraint solver for restrictions and requirements, attack costs and the
//! declaration as one reversible action.
//!
//! # Seam
//!
//! Everything is written against [`AttackHost`], an object-safe, card-agnostic seam (R4): the
//! host supplies the [`RuleSet`] of pass B, the attacking player, the creatures that player
//! controls with the facts only the state knows ([`AttackCandidate`]), the defending players,
//! the luminaries and battles on the battlefield, goad data and the evaluation of the
//! selectors of the attack rule effects. The solver consults only the rule kinds
//! `ATTACK_RESTRICTION`, `ATTACK_REQUIREMENT`, `ATTACK_COST` and `ATTACK_AS_THOUGH` (SRS 14.4.3)
//! applying to the attacking player ([`RuleSet::applying`]), plus goad (CR 701.15). Which players
//! are defending players (CR 506.2, 506.2a, 802.2, 801.2, 801.2d) is the host's job; the solver
//! never assumes two players.
//!
//! # Parameter conventions (untrusted JSON, R12)
//!
//! For all attack kinds, [`RuleModification::cost`](fineprint_dsl::ability::RuleModification)
//! holds the cost list and the params hold:
//!
//! - `"attackers"`: a selector, evaluated ONLY by [`AttackHost::attacker_matches`]. Absent means
//!   every creature (the host is not called).
//! - `"attackTarget"`: a selector, evaluated ONLY by [`AttackHost::target_matches`]. Absent means
//!   every target (the host is not called).
//! - `ATTACK_RESTRICTION` with no other recognised param: "the selected creatures can't attack
//!   [the selected targets]" (a pair restriction). Group forms (CR 802.3a: evaluated over the
//!   whole declaration; an entry with `"attackTarget"` counts only the attackers whose declared
//!   target it selects):
//!   - `"maxAttackers": n` (unsigned JSON integer): no more than `n` declared attackers that the
//!     `"attackers"` selector selects (all if absent) can attack;
//!   - `"notAlone": true`: a selected creature can't be declared if it would be the only
//!     declared (counted) attacker (CR 506.5). With `"minOthers": n` it needs `n` other ones;
//!   - `"alongside"`: a selector, evaluated ONLY by [`AttackHost::attacker_alongside`]: a selected
//!     creature can be declared only together with another declared (counted) creature that it
//!     selects (`"minOthers"`: with `n` such creatures);
//!   - `"onlyAlone": true`: a selected creature can be declared only as the only declared
//!     (counted) attacker.
//!
//!   `"maxAttackers"` and one of the others may be present; both then apply. A `"maxAttackers"` that is not an
//!   unsigned integer, or a `"notAlone"` that is not `true`, makes the whole entry ignored.
//! - `ATTACK_REQUIREMENT`: "the selected creatures attack [the selected targets] if able": one
//!   requirement per selected creature, obeyed iff the creature is declared (attacking a
//!   selected target when `"attackTarget"` is present). With `"perDeclaration":true`, one
//!   requirement for the whole declaration, obeyed if at least one selected attacker
//!   attacks a selected target. Incompatible with `"goaded"`.
//!   With `"ifAttacking"`, a selector: the requirement applies only to a declaration in which a
//!   creature that it selects attacks. An entry with `"declaredBy"` says who declares the
//!   attackers and requires nothing.
//! - `ATTACK_COST`: "the selected creatures can't attack [the selected targets] unless their
//!   controller pays the cost": the cost list once per matching declared attacker. `"per"` is
//!   `"EACH_ATTACKER"`, the only value; any other value or none is read as `"EACH_ATTACKER"`.
//!   A `"genericAmount"` that is still there is asked of [`AttackHost::attacker_price`].
//!   An entry without a cost list has no effect. With `"optional": true` the cost is offered to
//!   the player instead (CR 508.1g) and never gates an attack; see
//!   [`AttackState::offer_optional_cost`].
//! - `ATTACK_AS_THOUGH`: `"ignore": "DEFENDER"` removes the CR 702.3b bar from the selected
//!   creatures, with `"attackTarget"` only for the selected targets. `"ignore":"SUMMONING_SICKNESS"` removes the CR 302.6 bar only for
//!   this declaration. Other values do nothing.
//!
//! Unknown keys are ignored; nothing in a param ever panics.
//!
//! # Requirements and the maximum (CR 508.1d, 701.15)
//!
//! An `ATTACK_REQUIREMENT` with `"goaded": true` and an `"attackers"` selector contributes
//! its controller to each selected creature's set of goaders, instead of an ordinary
//! requirement. Multiple such entries from that player count only once (CR 701.15b-d).
//! The score unit is one requirement per creature: each `ATTACK_REQUIREMENT` entry selecting it,
//! and for each player goading it two requirements: "attacks each combat if able" (obeyed iff
//! declared) and "attacks a player other than that goader if able" (obeyed iff declared
//! attacking a player other than the goader). The goader set is a set (CR 701.15c, 701.15d).
//! [`max_requirements`] is the maximum, over every declaration that disobeys no restriction and
//! needs no attack cost to be paid (CR 508.1d second sentence), of [`requirements_obeyed`]. A
//! declaration is legal iff it disobeys no restriction and obeys at least that many
//! requirements: for a declaration without an attack cost "at least" is "exactly" (the maximum
//! is taken over it); a declaration that pays a cost voluntarily may obey more (see
//! `docs/DECISIONS.md`, "#67 FP-065 — Attack costs do not use 118.12a; cost-gated attacks are
//! never obligations").
//!
//! **Exactness and complexity.** The score is separable per creature, so the maximum is an
//! exact dynamic programme over the creatures in ascending id order whose state is the count of
//! counted attackers of each binding `"maxAttackers"` restriction (capped at its limit) and a
//! small state per restriction about company (four values for a plain `"notAlone"`). A creature's options with the same effect on
//! the state are merged (only the best score is kept), and a `"maxAttackers"` limit at or above
//! the number of eligible creatures is dropped. The worst case is
//! `O(C × O × Π(n_k + 1) × 4^J)` for `C` creatures with at most `O` distinct options each, `K`
//! binding limits `n_k` and `J` `"notAlone"` restrictions: polynomial for a fixed number of
//! group restrictions, exponential in their number (the general problem is NP-hard). With a few
//! group restrictions, 40 creatures and 4 targets take milliseconds; dozens of distinct binding
//! group restrictions at once would be slow, but the answer is never approximated.
//!
//! **Determinism (R3).** Only `Vec`, `BTreeMap` and `BTreeSet`; no floats; every iteration is in
//! ascending id or application order, so the output never depends on the host's list order.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::{CostAST, RuleKind};
use serde_json::Value;

use crate::casting::{
    CostBasis, CostError, ItemsAhead, LockedCost, ManaActivation, ManaComponent, PayError,
    PayOutcome, PayRolledBack, PayState, PayStopReason, determine_total_cost, pay_total_cost,
};
use crate::choice::{ChoiceContext, ChoiceError, ChoicePayload, ChoiceTarget, Interrupt};
use crate::layers::{CostStages, RuleEntry, RuleSet};
use crate::mana::{ManaPool, PaymentMethodOffer, SpendPurpose};
use crate::memory::SpellHistory;
use crate::permanent::{AttackState as PermanentAttack, AttackTarget, PermanentError, Permanents};
use crate::txn::{Transactional, Transactions, TxnError, TxnId};

/// The `"attackers"` selector param.
const ATTACKERS: &str = "attackers";
/// The `"attackTarget"` selector param.
const ATTACK_TARGET: &str = "attackTarget";
/// The `"maxAttackers"` group restriction param.
const MAX_ATTACKERS: &str = "maxAttackers";
/// The `"ifAttacking"` selector param of a requirement.
pub(crate) const IF_ATTACKING: &str = "ifAttacking";
/// The param of a requirement of attackers or blockers that says who declares them instead.
pub(crate) const DECLARED_BY: &str = "declaredBy";
/// The `"notAlone"` group restriction param.
const NOT_ALONE: &str = "notAlone";
/// The `"minOthers"` param of the group restrictions: how many other creatures it takes.
const MIN_OTHERS: &str = "minOthers";
/// The `"alongside"` group restriction param.
const ALONGSIDE: &str = "alongside";
/// The `"onlyAlone"` group restriction param.
const ONLY_ALONE: &str = "onlyAlone";
/// The param that binds attackers to the nearest opponent of their controller in a direction.
pub(crate) const ONLY_NEAREST: &str = "onlyNearestOpponent";
/// The param of the attackers that a restriction leaves out.
const EXCEPT_ATTACKERS: &str = "exceptAttackers";
/// The `"ignore"` param of `ATTACK_AS_THOUGH`.
const IGNORE: &str = "ignore";
/// The param of `ATTACK_COST` that the host works out for each attacker.
const GENERIC_AMOUNT: &str = "genericAmount";
/// The `"optional"` param of `ATTACK_COST` (CR 508.1g).
const OPTIONAL: &str = "optional";
/// The `"ignore"` value for defender.
const IGNORE_DEFENDER: &str = "DEFENDER";
/// The `"ignore"` value for creatures that came under control this turn (CR 302.6).
const IGNORE_SICKNESS: &str = "SUMMONING_SICKNESS";

/// One creature the attacking player controls, with the facts only the state knows
/// (REQ-TURN-002; CR 508.1a, 302.6, 702.3b, 702.20b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttackCandidate {
    /// The creature.
    pub id: ObjectId,
    /// Whether it is tapped (CR 508.1a: attackers must be untapped).
    pub tapped: bool,
    /// Whether it is also a battle (CR 508.1a: it can't attack).
    pub is_battle: bool,
    /// Whether it has haste (CR 508.1a, 302.6).
    pub has_haste: bool,
    /// Whether the attacking player has controlled it continuously since their most recent turn
    /// began (CR 302.6, 508.1a).
    pub controlled_since_turn_began: bool,
    /// Whether it has defender (CR 702.3b: it can't attack).
    pub has_defender: bool,
    /// Whether it has vigilance (CR 702.20b: attacking doesn't tap it).
    pub has_vigilance: bool,
}

/// The host seam of the declare-attackers solver (REQ-TURN-002). Object-safe: used as
/// `&dyn AttackHost`. Card-agnostic: the solver never branches on a card id or name (R4).
pub trait AttackHost {
    /// The rule set of pass B (CR 613.11) in force now.
    fn rule_set(&self) -> &RuleSet;

    /// The attacking player: the active player (CR 506.2).
    fn attacking_player(&self) -> PlayerId;

    /// Every creature the attacking player controls, in any order. An id listed more than once
    /// is merged conservatively (eligible only if every listing is; vigilance only if every
    /// listing has it).
    fn candidates(&self) -> Vec<AttackCandidate>;

    /// The players that may be attacked this combat. The host applies CR 506.2a, 802.2 and
    /// 801.2 (range of influence); the solver does not. The attacking player is never a target,
    /// even if listed.
    fn defending_players(&self) -> BTreeSet<PlayerId>;

    /// `(luminary, its controller)` for every luminary on the battlefield.
    fn luminaries(&self) -> Vec<(ObjectId, PlayerId)>;

    /// `(battle, its protector)` for every battle on the battlefield.
    fn battles(&self) -> Vec<(ObjectId, PlayerId)>;

    /// The players goading `creature` (CR 701.15b).
    fn goaded_by(&self, creature: ObjectId) -> BTreeSet<PlayerId>;

    /// Whether the entry's `"attackers"` selector selects `creature`. Called only when the param
    /// is present; the selector JSON is untrusted (R12): a selector the host can't read selects
    /// nothing.
    fn attacker_matches(&self, entry: &RuleEntry, creature: ObjectId) -> bool;

    /// Whether the entry's `"attackTarget"` selector selects `target` for `creature`. Called only
    /// when the param is present; a selector the host can't read selects nothing.
    fn target_matches(&self, entry: &RuleEntry, creature: ObjectId, target: AttackTarget) -> bool;

    /// Whether the entry's `"alongside"` selector selects `creature`. Called only when the param
    /// is present; a selector the host can't read selects nothing.
    fn attacker_alongside(&self, _entry: &RuleEntry, _creature: ObjectId) -> bool {
        false
    }

    /// Whether the entry's `"ifAttacking"` selector selects `creature`. Called only when the param
    /// is present; a selector the host can't read selects nothing.
    fn attacker_causes(&self, _entry: &RuleEntry, _creature: ObjectId) -> bool {
        false
    }

    /// The generic mana that an `ATTACK_COST` with an amount about each attacker asks for
    /// `creature`, if any.
    fn attacker_price(&self, _entry: &RuleEntry, _creature: ObjectId) -> Option<CostAST> {
        None
    }
}

/// A proposed attack declaration: each attacker with what it attacks (SRS 5.2 step 1).
pub type Declaration = BTreeMap<ObjectId, AttackTarget>;

/// The eligible attackers with their legal targets and the maximum number of requirements that
/// can be obeyed (REQ-TURN-002; the `DECLARE_ATTACKERS` payload, SRS 15.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttackOptions {
    /// Each eligible attacker with at least one legal target, ascending id; its targets players
    /// ascending, then permanents ascending.
    pub attackers: Vec<(ObjectId, Vec<AttackTarget>)>,
    /// [`max_requirements`].
    pub max_requirements: u64,
}

/// Why a declaration is illegal (CR 508.1, 734.1). Reported for the first failure in the order
/// 508.1a, 508.1b, 508.1c, 508.1d.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttackIllegal {
    /// The creature can't attack at all (CR 508.1a, 302.6, 702.3b): not a candidate, tapped, a
    /// battle, summoning sick without haste, or with defender.
    NotEligible(ObjectId),
    /// The creature can't attack that player, luminary or battle (CR 506.3, 508.1b,
    /// 310.9b).
    IllegalTarget(ObjectId, AttackTarget),
    /// The `ATTACK_RESTRICTION` entry is disobeyed (CR 508.1c). Goad imposes no restriction.
    RestrictionDisobeyed(EffectId),
    /// Fewer requirements are obeyed than the maximum (CR 508.1d).
    FewerRequirementsThanMax {
        /// Requirements this declaration obeys.
        obeyed: u64,
        /// The maximum without breaking a restriction or paying a cost.
        max: u64,
    },
}

/// The host operations of [`declare_attackers`] (REQ-TURN-002; CR 508.1f-m).
///
/// [`PayState`] pays the attack costs through [`pay_total_cost`], run on a copy of the state
/// whose cast hooks are no-ops: [`PayState::record_cast`] and [`PayState::queue_cast_triggers`]
/// of the host are never called (no spell is cast). The durable steps of the payment (CR 734.1)
/// are replayed on the caller's transactions with [`Transactional::carry_durable`].
/// [`PayState::purpose`], [`PayState::pay_cost_item`] and [`PayState::payment_methods`] receive
/// the lowest-id declared attacker as their `stack_object`.
pub trait AttackState: PayState + AttackHost {
    /// Taps a declared attacker (CR 508.1f: not a cost).
    ///
    /// # Errors
    /// A host failure; the whole declaration is then reversed.
    fn tap_creature(&mut self, id: ObjectId) -> Result<(), PayError>;

    /// Offers the optional cost of `entry` for the declared attacker `attacker` (CR 508.1g):
    /// asks the player and returns the cost items they chose to pay that are still to be paid
    /// with the total cost (CR 508.1h). A host may pay an item itself while choosing for it.
    /// The default declines.
    ///
    /// # Errors
    /// [`Interrupt::Pending`] when the player must decide, or a host failure; the whole
    /// declaration is then reversed.
    fn offer_optional_cost(
        &mut self,
        _ctx: &mut ChoiceContext<'_>,
        _entry: &RuleEntry,
        _attacker: ObjectId,
        _declaration: &Declaration,
    ) -> Result<Vec<CostAST>, Interrupt> {
        Ok(Vec::new())
    }

    /// Makes the creature an attacking creature attacking `target` (CR 508.1k).
    fn set_attacking(&mut self, id: ObjectId, target: AttackTarget);

    /// Puts the abilities that trigger on attackers being declared into the waiting queue
    /// (CR 508.1m). Called once, with the creatures that became attacking, only if there is one.
    fn queue_attack_triggers(&mut self, declaration: &Declaration);
}

/// The result of [`declare_attackers`] (REQ-TURN-002).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttackOutcome {
    /// The declaration is done: the creatures are tapped (except vigilance), the costs paid and
    /// the attackers marked attacking (CR 508.1f-m).
    Declared {
        /// The creatures tapped, ascending.
        tapped: Vec<ObjectId>,
    },
    /// The declaration is illegal (CR 508.1); nothing changed.
    Illegal(AttackIllegal),
    /// The costs could not be paid: the whole declaration was reversed, taps included
    /// (CR 508.1, 734.1).
    RolledBack(PayRolledBack),
    /// The player cancelled in the payment window: the same reversal (CR 734.1).
    Cancelled(PayRolledBack),
}

// ---------------------------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------------------------

/// What a group restriction asks about the company of each selected creature in a declaration
/// (CR 506.5, 508.1c, 509.1b). Shared with the blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Company {
    /// No other declared creature.
    Nobody,
    /// At least `n` other declared creatures that count as company.
    AtLeast(u32),
    /// At most `n` selected creatures in all.
    AtMost(u32),
}

impl Company {
    /// Reads the params of a restriction: `Some(None)` without any of them, `None` if they are
    /// malformed.
    pub(super) fn parse(params: &BTreeMap<String, Value>) -> Option<Option<Company>> {
        let flag = |key| match params.get(key) {
            None => Some(false),
            Some(Value::Bool(true)) => Some(true),
            Some(_) => None,
        };
        let (not_alone, only_alone) = (flag(NOT_ALONE)?, flag(ONLY_ALONE)?);
        let least = match params.get(MIN_OTHERS) {
            None => None,
            // The limit is far above any number of creatures.
            Some(v) => Some(u32::try_from(v.as_u64()?).unwrap_or(u32::MAX).min(1 << 24)),
        };
        let others = not_alone || params.contains_key(ALONGSIDE);
        match (others, only_alone, least) {
            (false, false, None) => Some(None),
            (false, true, None) => Some(Some(Company::Nobody)),
            (true, false, None) => Some(Some(Company::AtLeast(1))),
            (true, false, Some(n)) if n > 0 => Some(Some(Company::AtLeast(n))),
            _ => None,
        }
    }

    /// The state after one more declared creature, from 0 for none. `selected`: the restriction
    /// is about it; `counts`: it is company for the others. `None` if no declaration that has
    /// these creatures is legal.
    pub(super) fn step(self, state: u32, selected: bool, counts: bool) -> Option<u32> {
        match self {
            // 1: one that isn't selected, 2: a selected one, 3: several, none selected.
            Company::Nobody => match (state, selected) {
                (0, true) => Some(2),
                (0, false) => Some(1),
                (1 | 3, false) => Some(3),
                _ => None,
            },
            Company::AtMost(n) => {
                let now = state.saturating_add(u32::from(selected));
                (now <= n).then_some(now)
            }
            // The company so far, at most `n + 1`, and how much of it is needed: 0 nothing, 1 `n`
            // for a selected creature that isn't company itself, 2 `n + 1` for one that is.
            Company::AtLeast(n) => {
                let width = n + 2;
                let have = (state % width + u32::from(counts)).min(n + 1);
                let need = match (selected, counts) {
                    (false, _) => 0,
                    (true, false) => 1,
                    (true, true) => 2,
                };
                let need = if have > n { 0 } else { need.max(state / width) };
                Some(have + need * width)
            }
        }
    }

    /// Whether a declaration that ends in `state` obeys the restriction.
    pub(super) fn legal(self, state: u32) -> bool {
        match self {
            Company::Nobody | Company::AtMost(_) => true,
            Company::AtLeast(n) => {
                let (have, need) = (state % (n + 2), state / (n + 2));
                need == 0 || have + 1 >= n + need
            }
        }
    }

    /// Whether the declared `creatures`, each as [`Company::step`] takes it, obey the restriction.
    pub(super) fn obeyed(self, creatures: impl Iterator<Item = (bool, bool)>) -> bool {
        let mut creatures = creatures;
        creatures
            .try_fold(0, |state, (selected, counts)| {
                self.step(state, selected, counts)
            })
            .is_some_and(|state| self.legal(state))
    }
}

/// REQ-ING-008. What keeps a restriction about company or a direction from being carried out.
pub(crate) fn company_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    let keys = [
        MIN_OTHERS,
        ALONGSIDE,
        ONLY_ALONE,
        ONLY_NEAREST,
        EXCEPT_ATTACKERS,
    ];
    if !keys.iter().any(|key| rule.params.contains_key(*key)) {
        return None;
    }
    let attacks = rule.kind == RuleKind::AttackRestriction;
    let selector = |key: &str| {
        rule.params.get(key).is_none_or(|v| {
            serde_json::from_value::<fineprint_dsl::expr::ObjectSelectorAST>(v.clone()).is_ok()
        })
    };
    let sound = (attacks || rule.kind == RuleKind::BlockRestriction)
        && Company::parse(&rule.params).is_some()
        && selector(ALONGSIDE)
        && selector(EXCEPT_ATTACKERS)
        && (attacks || !rule.params.contains_key(EXCEPT_ATTACKERS))
        && rule.params.get(ONLY_NEAREST).is_none_or(|v| {
            attacks
                && v.as_str().is_some_and(|key| !key.is_empty())
                && !rule.params.contains_key(ATTACK_TARGET)
        });
    (!sound).then(|| {
        "minOthers, alongside, onlyAlone, onlyNearestOpponent and exceptAttackers belong to \
         ATTACK_RESTRICTION (the first three also to BLOCK_RESTRICTION), and one of them can't be \
         read here"
            .into()
    })
}

/// Whether `creature` is company in a restriction with [`Company`].
fn is_company(host: &dyn AttackHost, entry: &RuleEntry, creature: ObjectId) -> bool {
    !entry.modification.params.contains_key(ALONGSIDE) || host.attacker_alongside(entry, creature)
}

/// A parsed `ATTACK_RESTRICTION` entry.
#[derive(Clone, Copy)]
enum Restriction<'h> {
    /// "The selected creatures can't attack the selected targets" (CR 508.1c).
    Pair(&'h RuleEntry),
    /// A whole-declaration restriction (CR 508.1c, 506.5, 802.3a).
    Group {
        entry: &'h RuleEntry,
        max: Option<u64>,
        company: Option<Company>,
    },
}

impl<'h> Restriction<'h> {
    /// Parses `entry`; `None` when it is malformed (ignored, R12).
    fn parse(entry: &'h RuleEntry) -> Option<Restriction<'h>> {
        let params = &entry.modification.params;
        let max = match params.get(MAX_ATTACKERS) {
            None => None,
            Some(v) => Some(v.as_u64()?),
        };
        let company = Company::parse(params)?;
        if max.is_none() && company.is_none() {
            Some(Restriction::Pair(entry))
        } else {
            Some(Restriction::Group {
                entry,
                max,
                company,
            })
        }
    }

    fn entry(&self) -> &'h RuleEntry {
        match self {
            Restriction::Pair(e) | Restriction::Group { entry: e, .. } => e,
        }
    }
}

/// Everything the solver reads from the host, gathered once.
struct Model<'h> {
    host: &'h dyn AttackHost,
    /// Merged candidates, ascending id.
    candidates: BTreeMap<ObjectId, AttackCandidate>,
    /// The eligible creatures (CR 508.1a), ascending.
    eligible: BTreeSet<ObjectId>,
    /// Every player, luminary and battle that may be attacked (CR 506.3, 508.1b).
    targets: BTreeSet<AttackTarget>,
    /// The applicable restrictions, in application order.
    restrictions: Vec<Restriction<'h>>,
    /// The applicable requirements, in application order.
    requirements: Vec<&'h RuleEntry>,
    /// Requirements that reward the first qualifying attacker only.
    group_requirements: Vec<&'h RuleEntry>,
    /// Requirements that apply only beside certain attackers (`"ifAttacking"`).
    conditional: Vec<&'h RuleEntry>,
    /// The bars that only some targets lift: creature, and what to ignore for it.
    barred: Vec<(ObjectId, &'static str)>,
    /// The applicable attack costs with a cost list, in application order.
    costs: Vec<&'h RuleEntry>,
    /// The optional ones (CR 508.1g), which gate nothing.
    optional_costs: Vec<&'h RuleEntry>,
}

/// Merges duplicate listings of one id conservatively (order-independent, R3).
fn merge(a: AttackCandidate, b: AttackCandidate) -> AttackCandidate {
    AttackCandidate {
        id: a.id,
        tapped: a.tapped || b.tapped,
        is_battle: a.is_battle || b.is_battle,
        has_haste: a.has_haste && b.has_haste,
        controlled_since_turn_began: a.controlled_since_turn_began && b.controlled_since_turn_began,
        has_defender: a.has_defender || b.has_defender,
        has_vigilance: a.has_vigilance && b.has_vigilance,
    }
}

/// Whether `entry`'s `"attackers"` selector selects `creature` (absent: every creature).
fn selects_attacker(host: &dyn AttackHost, entry: &RuleEntry, creature: ObjectId) -> bool {
    !entry.modification.params.contains_key(ATTACKERS) || host.attacker_matches(entry, creature)
}

/// Whether `entry`'s `"attackTarget"` selector selects `target` (absent: every target).
fn selects_target(
    host: &dyn AttackHost,
    entry: &RuleEntry,
    creature: ObjectId,
    target: AttackTarget,
) -> bool {
    !(entry.modification.params.contains_key(ATTACK_TARGET)
        || entry.modification.params.contains_key(ONLY_NEAREST))
        || host.target_matches(entry, creature, target)
}

impl<'h> Model<'h> {
    fn new(host: &'h dyn AttackHost) -> Model<'h> {
        let rules: &'h RuleSet = host.rule_set();
        let attacker = host.attacking_player();
        let mut candidates: BTreeMap<ObjectId, AttackCandidate> = BTreeMap::new();
        for c in host.candidates() {
            let merged = match candidates.get(&c.id) {
                Some(prev) => merge(*prev, c),
                None => c,
            };
            candidates.insert(c.id, merged);
        }
        let as_though: Vec<&RuleEntry> =
            rules.applying(RuleKind::AttackAsThough, attacker).collect();
        let lifts = |id, restriction, everywhere: bool| {
            as_though.iter().any(|e| {
                e.modification.params.get(IGNORE).and_then(Value::as_str) == Some(restriction)
                    && !(everywhere && e.modification.params.contains_key(ATTACK_TARGET))
                    && selects_attacker(host, e, id)
            })
        };
        let ignores = |id, restriction| lifts(id, restriction, false);
        // CR 508.1b-c. A permission about some targets lifts the bar only there.
        let mut barred = Vec::new();
        for c in candidates.values() {
            let sick = !c.has_haste && !c.controlled_since_turn_began;
            for (bar, name) in [(sick, IGNORE_SICKNESS), (c.has_defender, IGNORE_DEFENDER)] {
                if bar && ignores(c.id, name) && !lifts(c.id, name, true) {
                    barred.push((c.id, name));
                }
            }
        }
        let eligible = candidates
            .values()
            .filter(|c| {
                // CR 508.1a, 302.6: untapped, not a battle, haste or continuous control.
                let basic = !c.tapped
                    && !c.is_battle
                    && (c.has_haste
                        || c.controlled_since_turn_began
                        || ignores(c.id, IGNORE_SICKNESS));
                // CR 702.3b: defender can't attack, unless an effect lets it attack as though
                // it didn't have defender.
                let defender_ok = !c.has_defender || ignores(c.id, IGNORE_DEFENDER);
                basic && defender_ok
            })
            .map(|c| c.id)
            .collect();

        // CR 506.2, 506.3, 508.1b, 802.3: players, their luminaries and the battles they
        // protect; the attacking player is never attacked (310.9b: a protector never attacks
        // its own battle).
        let mut defenders = host.defending_players();
        defenders.remove(&attacker);
        let mut targets: BTreeSet<AttackTarget> =
            defenders.iter().map(|&p| AttackTarget::Player(p)).collect();
        for (pw, controller) in host.luminaries() {
            if defenders.contains(&controller) {
                targets.insert(AttackTarget::Permanent(pw));
            }
        }
        for (battle, protector) in host.battles() {
            if defenders.contains(&protector) {
                targets.insert(AttackTarget::Permanent(battle));
            }
        }

        let restrictions = rules
            .applying(RuleKind::AttackRestriction, attacker)
            .filter_map(Restriction::parse)
            .collect();
        let (group_requirements, requirements) = rules
            .applying(RuleKind::AttackRequirement, attacker)
            .filter(|e| {
                let p = &e.modification.params;
                !p.contains_key(IF_ATTACKING)
                    && !p.contains_key(DECLARED_BY)
                    && p.get("perDeclaration")
                        .is_none_or(|value| value == true && !p.contains_key("goaded"))
            })
            .partition(|e| e.modification.params.contains_key("perDeclaration"));
        let conditional = rules
            .applying(RuleKind::AttackRequirement, attacker)
            .filter(|e| e.modification.params.contains_key(IF_ATTACKING))
            .collect();
        let (optional_costs, costs) = rules
            .applying(RuleKind::AttackCost, attacker)
            .filter(|e| {
                let m = &e.modification;
                m.cost.as_ref().is_some_and(|c| !c.is_empty())
                    || m.params.contains_key(GENERIC_AMOUNT) && !m.params.contains_key(OPTIONAL)
                    || m.cost.is_none()
                        && m.params.get(OPTIONAL) == Some(&Value::Bool(true))
                        && m.params.get("keyword").is_some_and(|v| v == "EXERT")
                        && match (m.params.get("linkId"), m.params.get("standalone")) {
                            (Some(Value::String(link)), None) => !link.is_empty(),
                            (None, Some(Value::Bool(true))) => true,
                            _ => false,
                        }
            })
            .partition(|e| e.modification.params.get(OPTIONAL) == Some(&Value::Bool(true)));
        Model {
            host,
            candidates,
            eligible,
            targets,
            restrictions,
            requirements,
            group_requirements,
            conditional,
            barred,
            costs,
            optional_costs,
        }
    }

    /// The model for judging `declaration`: with the requirements that its attackers bring about.
    /// They hold for whatever else the player could have declared beside those attackers.
    fn judging(mut self, declaration: &Declaration) -> Self {
        let host = self.host;
        let caused = self.conditional.iter().copied().filter(|e| {
            declaration
                .keys()
                .any(|&creature| host.attacker_causes(e, creature))
        });
        self.requirements.extend(caused);
        self
    }

    /// Whether `creature` can attack only some targets, and `target` isn't one of them.
    fn barred_from(&self, creature: ObjectId, target: AttackTarget) -> bool {
        self.barred.iter().any(|&(id, name)| {
            let attacker = self.host.attacking_player();
            let mut lifts = self
                .host
                .rule_set()
                .applying(RuleKind::AttackAsThough, attacker);
            id == creature
                && !lifts.any(|e| {
                    e.modification.params.get(IGNORE).and_then(Value::as_str) == Some(name)
                        && selects_attacker(self.host, e, creature)
                        && selects_target(self.host, e, creature, target)
                })
        })
    }

    /// The items that the attack cost `entry` asks for `creature` (CR 508.1h).
    fn price(&self, entry: &RuleEntry, creature: ObjectId) -> Vec<CostAST> {
        let mut items = entry.modification.cost.clone().unwrap_or_default();
        if entry.modification.params.contains_key(GENERIC_AMOUNT) {
            items.extend(self.host.attacker_price(entry, creature));
        }
        items
    }

    // CR 702.3b: ignore only the restriction generated by defender, never
    // an independent attack restriction that happens to select the same object.
    fn restricted(&self, e: &RuleEntry, creature: ObjectId, target: AttackTarget) -> bool {
        selects_attacker(self.host, e, creature)
            && selects_target(self.host, e, creature, target)
            && !(e.modification.params.get("keyword").and_then(Value::as_str)
                == Some(IGNORE_DEFENDER)
                && self
                    .host
                    .rule_set()
                    .applying(RuleKind::AttackAsThough, self.host.attacking_player())
                    .any(|r| {
                        r.modification.params.get(IGNORE).and_then(Value::as_str)
                            == Some(IGNORE_DEFENDER)
                            && selects_attacker(self.host, r, creature)
                    }))
    }

    /// CR 508.1c: whether a pair restriction forbids `creature` attacking `target`; the first
    /// such entry in application order.
    fn forbidding(&self, creature: ObjectId, target: AttackTarget) -> Option<EffectId> {
        self.restrictions.iter().find_map(|r| match r {
            Restriction::Pair(e) if self.restricted(e, creature, target) => Some(e.id),
            _ => None,
        })
    }

    /// CR 508.1d second sentence: whether attacking `target` with `creature` needs a cost.
    fn cost_gated(&self, creature: ObjectId, target: AttackTarget) -> bool {
        self.costs.iter().any(|e| {
            selects_attacker(self.host, e, creature)
                && selects_target(self.host, e, creature, target)
                && !self.price(e, creature).is_empty()
        })
    }

    /// The targets `creature` may attack without disobeying a pair restriction, ascending.
    fn allowed(&self, creature: ObjectId) -> Vec<AttackTarget> {
        self.targets
            .iter()
            .copied()
            .filter(|&t| self.forbidding(creature, t).is_none() && !self.barred_from(creature, t))
            .collect()
    }

    /// The scorer of `creature`'s requirements (CR 508.1d, 701.15b-d).
    fn scorer(&self, creature: ObjectId) -> Scorer<'_, 'h> {
        let mut goaders = self.host.goaded_by(creature);
        let mut selecting = Vec::new();
        for &entry in &self.requirements {
            if !selects_attacker(self.host, entry, creature) {
                continue;
            }
            let params = &entry.modification.params;
            match params.get("goaded") {
                None => selecting.push(entry),
                Some(Value::Bool(true)) if params.contains_key("attackers") => {
                    goaders.insert(entry.controller);
                }
                _ => (),
            }
        }
        Scorer {
            model: self,
            creature,
            selecting,
            goaders,
        }
    }

    /// The number of requirements `declaration` obeys.
    fn obeyed(&self, declaration: &Declaration) -> u64 {
        let groups = self
            .group_requirements
            .iter()
            .filter(|e| {
                declaration.iter().any(|(&c, &t)| {
                    selects_attacker(self.host, e, c) && selects_target(self.host, e, c, t)
                })
            })
            .count();
        declaration
            .iter()
            .map(|(&c, &t)| self.scorer(c).score(t))
            .fold(
                u64::try_from(groups).unwrap_or(u64::MAX),
                u64::saturating_add,
            )
    }

    /// CR 508.1c: the first disobeyed restriction in application order.
    fn disobeyed(&self, declaration: &Declaration) -> Option<EffectId> {
        self.restrictions.iter().find_map(|r| {
            let broken = match *r {
                Restriction::Pair(e) => declaration.iter().any(|(&c, &t)| self.restricted(e, c, t)),
                Restriction::Group {
                    entry,
                    max,
                    company,
                } => {
                    // CR 802.3a: an entry about specific targets counts only the creatures
                    // attacking them.
                    let counted: Vec<ObjectId> = declaration
                        .iter()
                        .filter(|&(&c, &t)| selects_target(self.host, entry, c, t))
                        .map(|(&c, _)| c)
                        .collect();
                    let over = max.is_some_and(|n| {
                        let k = counted
                            .iter()
                            .filter(|&&c| selects_attacker(self.host, entry, c))
                            .count();
                        u64::try_from(k).unwrap_or(u64::MAX) > n
                    });
                    // CR 506.5: a selected creature's company.
                    let alone = company.is_some_and(|company| {
                        !company.obeyed(counted.iter().map(|&c| {
                            (
                                selects_attacker(self.host, entry, c),
                                is_company(self.host, entry, c),
                            )
                        }))
                    });
                    over || alone
                }
            };
            broken.then(|| r.entry().id)
        })
    }
}

/// The requirements of one creature.
struct Scorer<'m, 'h> {
    model: &'m Model<'h>,
    creature: ObjectId,
    selecting: Vec<&'h RuleEntry>,
    goaders: BTreeSet<PlayerId>,
}

impl Scorer<'_, '_> {
    /// The requirements obeyed if the creature attacks `target` (CR 508.1d, 701.15b-d).
    fn score(&self, target: AttackTarget) -> u64 {
        let host = self.model.host;
        let mut n: u64 = 0;
        for e in &self.selecting {
            if selects_target(host, e, self.creature, target) {
                n = n.saturating_add(1);
            }
        }
        for &g in &self.goaders {
            // CR 701.15b: "attacks each combat if able".
            n = n.saturating_add(1);
            // CR 701.15b: "attacks a player other than [the goader] if able".
            if matches!(target, AttackTarget::Player(p) if p != g) {
                n = n.saturating_add(1);
            }
        }
        n
    }
}

// ---------------------------------------------------------------------------------------------
// The exact maximum
// ---------------------------------------------------------------------------------------------

/// How one option of a creature changes the solver state: for each binding limit whether it
/// counts, then for each restriction about company whether it is counted, selected and company.
/// The final component records which declaration-wide requirements this choice satisfies.
type Signature = (Vec<bool>, Vec<(bool, bool, bool)>, Vec<bool>);

/// CR 508.1d: the exact maximum of the requirements obeyed over every declaration that
/// disobeys no restriction and needs no cost (dynamic programme, see the module doc).
fn solve_max(model: &Model<'_>) -> u64 {
    solve(model, false).0
}

/// [`solve_max`], and with `trace` a declaration that reaches it.
fn solve(model: &Model<'_>, trace: bool) -> (u64, Declaration) {
    let host = model.host;
    let creatures: Vec<ObjectId> = model.eligible.iter().copied().collect();
    let creature_count = u64::try_from(creatures.len()).unwrap_or(u64::MAX);
    // Binding limits and restrictions about company.
    let mut limits: Vec<(&RuleEntry, u32)> = Vec::new();
    let mut alones: Vec<(&RuleEntry, Company)> = Vec::new();
    for r in &model.restrictions {
        if let Restriction::Group {
            entry,
            max,
            company,
        } = *r
        {
            // A limit at or above the number of creatures never binds.
            if let Some(n) = max
                && n < creature_count
            {
                limits.push((entry, u32::try_from(n).unwrap_or(u32::MAX)));
            }
            if let Some(company) = company {
                alones.push((entry, company));
            }
        }
    }

    let group_start = limits.len() + alones.len();
    let start: Vec<u32> = vec![0; group_start + model.group_requirements.len()];
    let mut states: BTreeMap<Vec<u32>, u64> = BTreeMap::new();
    states.insert(start, 0);
    // With `trace`, for each creature: how each state after it was reached.
    let mut trail = Vec::new();
    for &c in &creatures {
        // The options of c, merged by signature (best score kept); staying home changes nothing.
        let mut options: BTreeMap<Signature, (u64, Option<AttackTarget>)> = BTreeMap::new();
        options.insert(
            (
                vec![false; limits.len()],
                vec![(false, false, false); alones.len()],
                vec![false; model.group_requirements.len()],
            ),
            (0, None),
        );
        let scorer = model.scorer(c);
        for t in model.allowed(c) {
            // CR 508.1d: a cost-gated attack is never needed to reach the maximum.
            if model.cost_gated(c, t) {
                continue;
            }
            let sig: Signature = (
                limits
                    .iter()
                    .map(|(e, _)| selects_attacker(host, e, c) && selects_target(host, e, c, t))
                    .collect(),
                alones
                    .iter()
                    .map(|(e, _)| {
                        (
                            selects_target(host, e, c, t),
                            selects_attacker(host, e, c),
                            is_company(host, e, c),
                        )
                    })
                    .collect(),
                model
                    .group_requirements
                    .iter()
                    .map(|e| selects_attacker(host, e, c) && selects_target(host, e, c, t))
                    .collect(),
            );
            let score = scorer.score(t);
            let best = options.entry(sig).or_insert((score, Some(t)));
            if score > best.0 {
                *best = (score, Some(t));
            }
        }
        let mut next: BTreeMap<Vec<u32>, u64> = BTreeMap::new();
        let mut back = BTreeMap::new();
        for (state, &value) in &states {
            'option: for ((counts, alone, groups), &(score, target)) in &options {
                let mut s = state.clone();
                for (k, &member) in counts.iter().enumerate() {
                    if member {
                        let v = s[k].saturating_add(1);
                        if v > limits[k].1 {
                            continue 'option;
                        }
                        s[k] = v;
                    }
                }
                for (j, &(counted, selected, company)) in alone.iter().enumerate() {
                    if counted {
                        let slot = &mut s[limits.len() + j];
                        let Some(next) = alones[j].1.step(*slot, selected, company) else {
                            continue 'option;
                        };
                        *slot = next;
                    }
                }
                let mut total = value.saturating_add(score);
                for (met, recorded) in groups.iter().zip(&mut s[group_start..]) {
                    if *met && *recorded == 0 {
                        total = total.saturating_add(1);
                        *recorded = 1;
                    }
                }
                if trace && next.get(&s).is_none_or(|&best| total > best) {
                    back.insert(s.clone(), (state.clone(), target.map(|t| (c, t))));
                }
                let best = next.entry(s).or_insert(0);
                *best = (*best).max(total);
            }
        }
        states = next;
        if trace {
            trail.push(back);
        }
    }
    let mut max = 0;
    let mut end = None;
    for (s, &v) in &states {
        let legal = s[limits.len()..group_start]
            .iter()
            .zip(&alones)
            .all(|(&v, (_, company))| company.legal(v));
        if legal && v > max {
            (max, end) = (v, Some(s));
        }
    }
    let mut witness = Declaration::new();
    let mut at = end.cloned();
    for back in trail.iter().rev() {
        let Some((from, step)) = at.and_then(|s| back.get(&s)) else {
            break;
        };
        witness.extend(*step);
        at = Some(from.clone());
    }
    (max, witness)
}

// ---------------------------------------------------------------------------------------------
// Public functions
// ---------------------------------------------------------------------------------------------

/// The eligible attackers with their legal targets and the maximum number of requirements
/// (REQ-TURN-002; CR 508.1a-d, 506.3, 310.9b, 802.3).
///
/// A creature is listed iff it is eligible (CR 508.1a, 302.6, 702.3b) and has at least one
/// target that no pair restriction forbids (CR 508.1c). Group restrictions (`"maxAttackers"`,
/// `"notAlone"`) are not applied to the list; cost-gated targets are listed (the cost may be
/// paid).
#[must_use]
pub fn attack_options(host: &dyn AttackHost) -> AttackOptions {
    let model = Model::new(host);
    let attackers = model
        .eligible
        .iter()
        .map(|&c| (c, model.allowed(c)))
        .filter(|(_, targets)| !targets.is_empty())
        .collect();
    AttackOptions {
        attackers,
        max_requirements: solve_max(&model),
    }
}

/// The `DECLARE_ATTACKERS` payload of `options` (REQ-TURN-002, SRS 15.3; CR 508.1).
#[must_use]
pub fn declare_attackers_payload(options: &AttackOptions) -> ChoicePayload {
    ChoicePayload::DeclareAttackers {
        attackers: options
            .attackers
            .iter()
            .map(|(c, targets)| (*c, targets.iter().map(|&t| choice_target(t)).collect()))
            .collect(),
        max_requirements: options.max_requirements,
    }
}

/// REQ-ING-008. Why the solvers would misread the requirement `rule`: `"ifAttacking"` stands beside
/// neither `"goaded"` nor `"perDeclaration"`, and `"declaredBy"` alone, with the controller.
pub(crate) fn requirement_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    let attack = rule.kind == RuleKind::AttackRequirement;
    if !attack && rule.kind != RuleKind::BlockRequirement {
        return None;
    }
    let params = &rule.params;
    if let Some(value) = params.get(super::block::RANDOM_PILES) {
        let known = |k: &String| k == super::block::RANDOM_PILES || k == "players";
        let sound = !attack && *value == true && params.keys().all(known);
        return (!sound)
            .then(|| "randomPiles is true, in a BLOCK_REQUIREMENT with players alone".into());
    }
    if let Some(who) = params.get(DECLARED_BY) {
        let named = *who == serde_json::json!({"ref":"CONTROLLER"})
            || !attack && *who == serde_json::json!({"ref":"ACTIVE_PLAYER"});
        let sound = named && params.keys().all(|k| k == DECLARED_BY || k == "players");
        return (!sound).then(|| {
            "declaredBy names the CONTROLLER, or the ACTIVE_PLAYER for blocks, and stands alone"
                .into()
        });
    }
    let cause = params.get(IF_ATTACKING)?;
    let selector = |v: &Value| {
        serde_json::from_value::<fineprint_dsl::expr::ObjectSelectorAST>(v.clone()).is_ok()
    };
    let sound = attack
        && selector(cause)
        && params.get(ATTACKERS).is_none_or(selector)
        && params.keys().all(|k| {
            [
                IF_ATTACKING,
                ATTACKERS,
                EXCEPT_ATTACKERS,
                ATTACK_TARGET,
                "players",
            ]
            .contains(&k.as_str())
        });
    (!sound).then(|| "ifAttacking needs an ordinary ATTACK_REQUIREMENT and a selector".into())
}

/// The choice-protocol form of an attack target.
fn choice_target(target: AttackTarget) -> ChoiceTarget {
    match target {
        AttackTarget::Player(p) => ChoiceTarget::Player(p),
        AttackTarget::Permanent(o) => ChoiceTarget::Object(o),
    }
}

/// The maximum number of requirements that can be obeyed by a declaration that disobeys no
/// restriction and needs no attack cost (REQ-TURN-002; CR 508.1d, 701.15). Exact.
#[must_use]
pub fn max_requirements(host: &dyn AttackHost) -> u64 {
    solve_max(&Model::new(host))
}

/// A declaration that obeys [`max_requirements`], disobeys no restriction and needs no attack
/// cost; empty when the maximum is 0. The same host gives the same one (R3).
#[must_use]
pub fn attack_witness(host: &dyn AttackHost) -> Declaration {
    solve(&Model::new(host), true).1
}

/// The number of requirements `declaration` obeys (REQ-TURN-002; CR 508.1d, 701.15b-d): one per
/// `ATTACK_REQUIREMENT` entry selecting a declared creature whose declared target it selects,
/// capped at one per entry marked `perDeclaration`, and for each goader of a declared creature one, plus one more if it attacks a player other
/// than that goader. Eligibility and targets are not checked here.
#[must_use]
pub fn requirements_obeyed(host: &dyn AttackHost, declaration: &Declaration) -> u64 {
    Model::new(host).judging(declaration).obeyed(declaration)
}

/// Checks `declaration` (REQ-TURN-002; CR 508.1a-d) and returns the number of requirements it
/// obeys.
///
/// # Errors
/// The first failure in the order: [`AttackIllegal::NotEligible`] (CR 508.1a, ascending id),
/// [`AttackIllegal::IllegalTarget`] (CR 508.1b, ascending id),
/// [`AttackIllegal::RestrictionDisobeyed`] (CR 508.1c, application order),
/// [`AttackIllegal::FewerRequirementsThanMax`] (CR 508.1d: fewer than [`max_requirements`]; a
/// declaration paying an attack cost may obey more than it).
pub fn check_declaration(
    host: &dyn AttackHost,
    declaration: &Declaration,
) -> Result<u64, AttackIllegal> {
    let model = Model::new(host).judging(declaration);
    // CR 508.1a.
    if let Some(&c) = declaration.keys().find(|c| !model.eligible.contains(c)) {
        return Err(AttackIllegal::NotEligible(c));
    }
    // CR 508.1b, 506.3.
    if let Some((&c, &t)) = declaration
        .iter()
        .find(|&(&c, t)| !model.targets.contains(t) || model.barred_from(c, *t))
    {
        return Err(AttackIllegal::IllegalTarget(c, t));
    }
    // CR 508.1c.
    if let Some(id) = model.disobeyed(declaration) {
        return Err(AttackIllegal::RestrictionDisobeyed(id));
    }
    // CR 508.1d.
    let obeyed = model.obeyed(declaration);
    let max = solve_max(&model);
    if obeyed < max {
        return Err(AttackIllegal::FewerRequirementsThanMax { obeyed, max });
    }
    Ok(obeyed)
}

/// The attack cost items of `declaration` (REQ-TURN-002; CR 508.1h): for each applicable
/// `ATTACK_COST` entry in application order, its cost list once per declared attacker it
/// selects whose declared target it selects, ascending attacker id. Optional costs (CR 508.1g)
/// are not included.
#[must_use]
pub fn attack_costs(host: &dyn AttackHost, declaration: &Declaration) -> Vec<CostAST> {
    let model = Model::new(host);
    let mut out = Vec::new();
    for e in &model.costs {
        for (&c, &t) in declaration {
            if selects_attacker(host, e, c) && selects_target(host, e, c, t) {
                out.extend(model.price(e, c));
            }
        }
    }
    out
}

/// The optional attack costs of `declaration` (CR 508.1g): each entry with a declared attacker it
/// selects whose declared target it selects, in application order, then ascending attacker id.
fn optional_attack_costs(
    host: &dyn AttackHost,
    declaration: &Declaration,
) -> Vec<(RuleEntry, ObjectId)> {
    let model = Model::new(host);
    let mut out = Vec::new();
    for e in &model.optional_costs {
        for (&c, &t) in declaration {
            if selects_attacker(host, e, c) && selects_target(host, e, c, t) {
                out.push(((*e).clone(), c));
            }
        }
    }
    out
}

// The resolver gets a single ordered list, so two instances of
// the same cost still contribute two independent symbol choices.
pub(crate) type LockCombatCost = fn(
    &mut ChoiceContext<'_>,
    PlayerId,
    ObjectId,
    Vec<CostAST>,
    &str,
) -> Result<Option<LockedCost>, Interrupt>;

/// The locked total attack cost of `items` (REQ-TURN-002; CR 508.1h): each `PAY_MANA` item is
/// one additional cost, the other items are paid in order. No cost increase, reduction or
/// total-cost effect applies to attack costs (they are not spells, CR 601.2f does not apply).
///
/// # Errors
/// [`CostError`] if a mana item can't be resolved without a choice (`{X}`, `{Y}`, `{Z}`, a
/// hybrid or LifePaid symbol); [`declare_attackers`] then reverses the declaration.
pub fn total_attack_cost(items: &[CostAST]) -> Result<LockedCost, CostError> {
    let mut other = Vec::new();
    let mut additional = Vec::new();
    for item in items {
        match item {
            CostAST::PayMana { mana } => {
                additional.push(CostBasis::from_mana_cost(
                    Some(mana),
                    None,
                    &[],
                    Vec::new(),
                )?);
            }
            _ => other.push(item.clone()),
        }
    }
    determine_total_cost(
        &CostBasis::free(other),
        &additional,
        &CostStages::default(),
        &[],
    )
}

/// A transaction error as a procedure error.
fn txn_error(e: &TxnError) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!("declare_attackers: {e}")))
}

/// Rolls `checkpoint` back.
pub(super) fn undo<S: PayState>(
    txn: &mut Transactions<S>,
    checkpoint: TxnId,
) -> Result<PayRolledBack, Interrupt> {
    let report = txn.rollback(checkpoint).map_err(|e| txn_error(&e))?;
    Ok(PayRolledBack {
        reason: PayStopReason::UnpayableCost,
        state_hash: report.state_hash,
        priority_player: report.priority_player,
    })
}

/// Declares attackers as one reversible turn-based action (REQ-TURN-002; CR 508.1, 508.1f-m,
/// 734.1).
///
/// Takes a checkpoint (innermost) on `txn`, checks the declaration (CR 508.1a-d), taps every
/// declared creature without vigilance (CR 508.1f, 702.20b), offers the optional costs
/// ([`AttackState::offer_optional_cost`], CR 508.1g), pays the total attack cost
/// (CR 508.1h-j) through [`pay_total_cost`] with the lowest-id attacker as its `stack_object`,
/// then makes each declared creature the attacking player still controls an attacking creature
/// (CR 508.1k) and queues the attack triggers (CR 508.1m). No partial effect survives an outcome
/// other than [`AttackOutcome::Declared`], and no checkpoint is left open.
///
/// A total cost that can't be determined ([`total_attack_cost`] fails) reverses the declaration
/// as [`AttackOutcome::RolledBack`] with [`PayStopReason::UnpayableCost`].
///
/// # Errors
/// [`Interrupt::Pending`] when the player must decide in the payment window (propagate it;
/// nothing has changed, the run is replay-safe), and [`Interrupt::Error`] for a protocol error
/// or a host failure to tap (the declaration is then reversed).
pub fn declare_attackers<S: AttackState>(
    txn: &mut Transactions<S>,
    ctx: &mut ChoiceContext<'_>,
    declaration: &Declaration,
) -> Result<AttackOutcome, Interrupt> {
    declare_attackers_with(txn, ctx, declaration, |_, _, _, items, _| {
        Ok(total_attack_cost(&items).ok())
    })
}

// CR 508.1h. The live host can ask for a payment option per
// hybrid or life symbol once all participants have been declared.
pub(crate) fn declare_attackers_with<S: AttackState>(
    txn: &mut Transactions<S>,
    ctx: &mut ChoiceContext<'_>,
    declaration: &Declaration,
    lock: super::attack::LockCombatCost,
) -> Result<AttackOutcome, Interrupt> {
    let depth = txn.depth();
    // CR 508.1, 734.1: the whole declaration is one action that can be reversed.
    let checkpoint = txn.checkpoint();
    // CR 508.1a-d.
    if let Err(illegal) = check_declaration(txn.state(), declaration) {
        undo(txn, checkpoint)?;
        return Ok(AttackOutcome::Illegal(illegal));
    }
    let vigilant: BTreeSet<ObjectId> = Model::new(txn.state())
        .candidates
        .values()
        .filter(|c| c.has_vigilance)
        .map(|c| c.id)
        .collect();
    // CR 508.1f, 702.20b: tapping isn't a cost; vigilance doesn't tap.
    let mut tapped = Vec::new();
    for &c in declaration.keys() {
        if vigilant.contains(&c) {
            continue;
        }
        if let Err(e) = txn.state_mut().tap_creature(c) {
            undo(txn, checkpoint)?;
            return Err(Interrupt::Error(ChoiceError::Procedure(format!(
                "declare_attackers: object {} could not be tapped: {e:?}",
                c.get()
            ))));
        }
        tapped.push(c);
    }
    // CR 508.1g: the player chooses which optional costs to pay.
    let mut chosen = Vec::new();
    for (entry, attacker) in optional_attack_costs(txn.state(), declaration) {
        match txn
            .state_mut()
            .offer_optional_cost(ctx, &entry, attacker, declaration)
        {
            Ok(items) => chosen.extend(items),
            Err(interrupt) => {
                undo(txn, checkpoint)?;
                return Err(interrupt);
            }
        }
    }
    // CR 508.1h-j: total cost, locked in, mana abilities, then payment; no partial payment.
    let mut items = attack_costs(txn.state(), declaration);
    items.extend(chosen);
    if items.is_empty() {
        txn.commit(checkpoint).map_err(|e| txn_error(&e))?;
    } else {
        let player = txn.state().attacking_player();
        // Non-empty: a cost needs a declared attacker.
        let Some(&stack_object) = declaration.keys().next() else {
            return undo(txn, checkpoint).map(AttackOutcome::RolledBack);
        };
        let locked = match lock(ctx, player, stack_object, items, "CR 508.1h") {
            Ok(Some(cost)) => cost,
            Ok(None) => return undo(txn, checkpoint).map(AttackOutcome::RolledBack),
            Err(interrupt) => {
                undo(txn, checkpoint)?;
                return Err(interrupt);
            }
        };
        match pay_attack_cost(txn, checkpoint, depth, ctx, player, stack_object, &locked)? {
            Paid::Done => {}
            Paid::RolledBack(r) => return Ok(AttackOutcome::RolledBack(r)),
            Paid::Cancelled(r) => return Ok(AttackOutcome::Cancelled(r)),
        }
    }
    // CR 508.1k: each chosen creature still controlled by the active player attacks.
    let still: BTreeSet<ObjectId> = txn.state().candidates().into_iter().map(|c| c.id).collect();
    let attacking: Declaration = declaration
        .iter()
        .filter(|(c, _)| still.contains(c))
        .map(|(&c, &t)| (c, t))
        .collect();
    let state = txn.state_mut();
    for (&c, &t) in &attacking {
        state.set_attacking(c, t);
    }
    // CR 508.1m.
    if !attacking.is_empty() {
        state.queue_attack_triggers(&attacking);
    }
    Ok(AttackOutcome::Declared { tapped })
}

/// The payment of the attack cost, as far as [`declare_attackers`] needs it.
pub(super) enum Paid {
    /// The cost was paid; the checkpoint is committed.
    Done,
    /// The cost could not be paid; the checkpoint is rolled back.
    RolledBack(PayRolledBack),
    /// The player cancelled; the checkpoint is rolled back.
    Cancelled(PayRolledBack),
}

/// The state seen by [`pay_total_cost`] while an attack cost is paid: the host state with its
/// cast hooks ([`PayState::record_cast`], [`PayState::queue_cast_triggers`]) replaced by no-ops,
/// since no spell is cast (CR 508.1h-j), plus the durable steps carried by a rollback
/// (CR 734.1), recorded so they can be replayed on the caller's transactions. The record is not
/// part of the state hash.
#[derive(Clone)]
pub(super) struct NoCastHooks<S> {
    inner: S,
    carried: Vec<(S, S)>,
}

impl<S: Transactional> Transactional for NoCastHooks<S> {
    fn state_hash(&self) -> fineprint_base::hash::Digest {
        self.inner.state_hash()
    }

    fn priority_player(&self) -> Option<PlayerId> {
        self.inner.priority_player()
    }

    fn carry_durable(restored: Self, before: &Self, after: &Self) -> Self {
        let mut carried = restored.carried;
        carried.push((before.inner.clone(), after.inner.clone()));
        NoCastHooks {
            inner: S::carry_durable(restored.inner, &before.inner, &after.inner),
            carried,
        }
    }
}

impl<S: PayState> PayState for NoCastHooks<S> {
    fn mana_pool(&self, player: PlayerId) -> &ManaPool {
        self.inner.mana_pool(player)
    }

    fn mana_pool_mut(&mut self, player: PlayerId) -> &mut ManaPool {
        self.inner.mana_pool_mut(player)
    }

    fn available_mana_abilities(&self, player: PlayerId) -> Vec<(ObjectId, String)> {
        self.inner.available_mana_abilities(player)
    }

    fn activate_mana_ability(
        &mut self,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
    ) -> Result<ManaActivation, PayError> {
        self.inner.activate_mana_ability(player, source, ability_id)
    }

    fn last_activation_removed(&self, player: PlayerId) -> Option<Vec<usize>> {
        self.inner.last_activation_removed(player)
    }

    fn cost_is_late(&self, player: PlayerId, item: &CostAST) -> bool {
        self.inner.cost_is_late(player, item)
    }

    fn begin_items(&mut self, player: PlayerId, stack_object: ObjectId, items: &[&CostAST]) {
        self.inner.begin_items(player, stack_object, items);
    }

    fn items_ahead(&self) -> Option<&ItemsAhead> {
        self.inner.items_ahead()
    }

    fn set_items_ahead(&mut self, ahead: Option<ItemsAhead>) {
        self.inner.set_items_ahead(ahead);
    }

    fn pool_pays_items(
        &self,
        player: PlayerId,
        stack_object: ObjectId,
        items: &[&CostAST],
    ) -> bool {
        self.inner.pool_pays_items(player, stack_object, items)
    }

    fn pay_cost_item(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        self.inner.pay_cost_item(player, stack_object, item)
    }

    fn pay_life(&mut self, player: PlayerId, amount: u64) -> Result<(), PayError> {
        self.inner.pay_life(player, amount)
    }

    fn payment_methods(
        &self,
        player: PlayerId,
        stack_object: ObjectId,
        cost: &LockedCost,
    ) -> Vec<PaymentMethodOffer> {
        self.inner.payment_methods(player, stack_object, cost)
    }

    fn apply_payment_method(
        &mut self,
        player: PlayerId,
        stack_object: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        self.inner
            .apply_payment_method(player, stack_object, offer, objects, remaining)
    }

    fn mana_output_count(&self, player: PlayerId, source: ObjectId, ability_id: &str) -> usize {
        self.inner.mana_output_count(player, source, ability_id)
    }

    fn activate_mana_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        source: ObjectId,
        ability_id: &str,
        output: usize,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        self.inner
            .activate_mana_with_choices(ctx, player, source, ability_id, output)
    }

    fn apply_payment_method_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<Result<ManaComponent, PayError>, Interrupt> {
        self.inner.apply_payment_method_with_choices(
            ctx,
            player,
            stack_object,
            offer,
            objects,
            remaining,
        )
    }

    fn pay_cost_item_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        stack_object: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        self.inner
            .pay_cost_item_with_choices(ctx, player, stack_object, item)
    }

    // No spell is cast: the host's cast hooks are never reached.
    fn record_cast(&mut self, _player: PlayerId, _stack_object: ObjectId, _history: SpellHistory) {}

    fn queue_cast_triggers(&mut self, _player: PlayerId, _stack_object: ObjectId) {}

    fn purpose(&self, player: PlayerId, stack_object: ObjectId) -> SpendPurpose {
        self.inner.purpose(player, stack_object)
    }
}

/// Replays durable steps on `txn` as durable sub-transactions (CR 734.1), so they survive the
/// rollback of the declaration and of any ancestor.
pub(super) fn replay_durable<S: PayState>(
    txn: &mut Transactions<S>,
    steps: &[(S, S)],
) -> Result<(), Interrupt> {
    for (before, after) in steps {
        let nested = txn.checkpoint();
        let carried = S::carry_durable(txn.state().clone(), before, after);
        *txn.state_mut() = carried;
        txn.commit_durable(nested).map_err(|e| txn_error(&e))?;
    }
    Ok(())
}

/// CR 508.1h-j, 734.1: pays `locked` through [`pay_total_cost`] on a [`NoCastHooks`] copy of
/// the state and transfers the result to `txn`, closing `checkpoint` (innermost): committed
/// after a payment, rolled back otherwise. Durable steps of the payment (library-touching mana
/// activations and cost items) are replayed as durable sub-transactions in both cases.
pub(super) fn pay_attack_cost<S: PayState>(
    txn: &mut Transactions<S>,
    checkpoint: TxnId,
    depth: usize,
    ctx: &mut ChoiceContext<'_>,
    player: PlayerId,
    stack_object: ObjectId,
    locked: &LockedCost,
) -> Result<Paid, Interrupt> {
    let mut scratch = Transactions::new(NoCastHooks {
        inner: txn.state().clone(),
        carried: Vec::new(),
    });
    // The root frame collects the durable steps of a committed payment.
    let root = scratch.checkpoint();
    let pay = scratch.checkpoint();
    let paid = pay_total_cost(
        &mut scratch,
        pay,
        ctx,
        player,
        stack_object,
        locked,
        SpellHistory::default(),
    );
    let reversed = |txn: &mut Transactions<S>, r: PayRolledBack, steps: &[(S, S)]| {
        let report = undo(txn, checkpoint)?;
        replay_durable(txn, steps)?;
        Ok::<_, Interrupt>(PayRolledBack {
            reason: r.reason,
            state_hash: txn.state().state_hash(),
            priority_player: report.priority_player,
        })
    };
    match paid {
        Ok(PayOutcome::Committed { .. }) => {
            // Which steps were durable: a probe rollback of the root carries exactly them.
            let mut probe = scratch.clone();
            probe.rollback(root).map_err(|e| txn_error(&e))?;
            let steps = probe.state().carried.clone();
            let final_state = scratch.state().inner.clone();
            replay_durable(txn, &steps)?;
            *txn.state_mut() = final_state;
            txn.commit(checkpoint).map_err(|e| txn_error(&e))?;
            Ok(Paid::Done)
        }
        // CR 508.1, 734.1: the entire declaration is reversed, taps included.
        Ok(PayOutcome::RolledBack(r)) => {
            let steps = scratch.state().carried.clone();
            Ok(Paid::RolledBack(reversed(txn, r, &steps)?))
        }
        Ok(PayOutcome::Cancelled(r)) => {
            let steps = scratch.state().carried.clone();
            Ok(Paid::Cancelled(reversed(txn, r, &steps)?))
        }
        Err(interrupt) => {
            // Pending: nothing may change (replay-safe); close our checkpoint.
            if txn.depth() > depth {
                undo(txn, checkpoint)?;
            }
            Err(interrupt)
        }
    }
}

/// Applies the protector changes reported by the state-based-action pass to combat
/// (REQ-TURN-002; CR 506.4, 506.4c): each listed battle that is being attacked is removed from
/// combat, so it stops being attacked and its attackers keep attacking nothing. Battles not
/// being attacked are left alone. Ascending battle id.
///
/// # Errors
/// [`PermanentError`] from [`Permanents::remove_from_combat`].
pub fn apply_protector_changes(
    permanents: &mut Permanents,
    protectors_chosen: &[(ObjectId, PlayerId)],
) -> Result<(), PermanentError> {
    let battles: BTreeSet<ObjectId> = protectors_chosen.iter().map(|&(b, _)| b).collect();
    for battle in battles {
        let attacked = PermanentAttack::Attacking(Some(AttackTarget::Permanent(battle)));
        let is_attacked = permanents
            .ids()
            .into_iter()
            .filter_map(|id| permanents.get(id))
            .any(|p| p.combat().attack == attacked);
        if is_attacked {
            // CR 506.4: its protector changed; CR 506.4c: its attackers stay attacking.
            permanents.remove_from_combat(battle)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "attack_tests.rs"]
mod attack_tests;
