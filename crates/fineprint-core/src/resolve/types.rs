// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The data of resolution: stack entries, spell facts, target checks, routes and outcomes
//! (REQ-CAST-002; CR 608).

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::effect::Instruction;

use crate::choice::ChoiceTarget;
use crate::triggers::PendingTrigger;

/// One chosen target of one instance of the word "target" (CR 608.2b). The same target chosen
/// in two slots is two records, checked independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TargetRecord {
    /// The target slot (the instance of the word "target"), 0-based.
    pub slot: u32,
    /// The chosen player or object.
    pub target: ChoiceTarget,
}

crate::rename::rename_ids!(TargetRecord { target } keep { slot });

/// A keyword that exiles the spell "instead of putting it anywhere else any time it would leave
/// the stack" when its cost was paid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExileInstead {
    /// Flashback (CR 702.34a).
    Flashback,
    /// Harmonize (CR 702.180a).
    Harmonize,
}

/// The kind of a permanent spell, as far as resolution cares (CR 608.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PermanentSpellKind {
    /// A permanent spell that is not an Aura and not mutating (CR 608.3a).
    Plain,
    /// An Aura spell (CR 608.3c).
    Aura,
    /// A bestowed Aura spell (CR 702.103e): with an illegal target it resolves as a creature.
    BestowedAura,
    /// A mutating creature spell (CR 702.140b, 702.140c): with a legal target it merges.
    Mutating,
}

/// The facts of a spell that decide its final step (CR 608.2n, 608.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellFacts {
    /// The permanent kind; `None` for an instant or sorcery spell.
    pub permanent: Option<PermanentSpellKind>,
    /// Whether this is a copy of a spell (CR 707.10f, 608.3f).
    pub is_copy: bool,
    /// The flashback-style keyword whose cost was paid, if any (CR 702.34a, 702.180a).
    pub exile_instead: Option<ExileInstead>,
    /// Cast as an Adventure (CR 716.3d).
    pub adventure: bool,
    /// Cast as an Omen (CR 721.3d).
    pub omen: bool,
    /// A paradigm spell (CR 702.192a).
    pub paradigm: bool,
    /// The buyback cost was paid (CR 702.27a).
    pub buyback_paid: bool,
}

impl SpellFacts {
    /// An instant or sorcery spell with no keyword or cast-mode fact.
    #[must_use]
    pub fn instant_or_sorcery() -> SpellFacts {
        SpellFacts {
            permanent: None,
            is_copy: false,
            exile_instead: None,
            adventure: false,
            omen: false,
            paradigm: false,
            buyback_paid: false,
        }
    }

    /// A permanent spell of `kind` with no keyword or cast-mode fact.
    #[must_use]
    pub fn permanent(kind: PermanentSpellKind) -> SpellFacts {
        SpellFacts {
            permanent: Some(kind),
            ..SpellFacts::instant_or_sorcery()
        }
    }
}

/// What a stack object is (CR 608.2, 608.3).
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::large_enum_variant,
    reason = "Public stack entries own the pending trigger by value. Boxing it changes the host contract and adds a per-trigger allocation."
)]
pub enum EntryKind {
    /// A spell, with the facts of its final step.
    Spell(SpellFacts),
    /// A triggered ability; its `optional` flag decides the "may" question (CR 603.5).
    Triggered(PendingTrigger),
    /// An activated ability.
    Activated,
}

impl crate::rename::Rename for EntryKind {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        match self {
            Self::Triggered(a) => {
                a.rename(to);
            }
            Self::Spell(_) | Self::Activated => (),
        }
    }
}

/// A host's view of one stack object at the start of its resolution (REQ-CAST-002).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackEntry {
    /// The stack object.
    pub id: ObjectId,
    /// Its controller.
    pub controller: PlayerId,
    /// A spell's owner; for an ability, its controller.
    pub owner: PlayerId,
    /// An ability's source object (`None` for a spell or a sourceless trigger).
    pub source: Option<ObjectId>,
    /// Spell, triggered or activated ability.
    pub kind: EntryKind,
    /// The chosen targets, ascending slot then host order; empty when nothing was targeted.
    pub targets: Vec<TargetRecord>,
    /// A `Triggered` entry whose ability has an intervening "if" clause (CR 603.4).
    pub has_intervening_if: bool,
    /// The instructions to run, in printed order, modes already selected (CR 608.2c).
    pub instructions: Vec<Instruction>,
}

crate::rename::rename_ids!(StackEntry { id, source, kind, targets } keep { controller, owner, has_intervening_if, instructions });

/// Which information of the ability's source to use (CR 608.2b, 608.2h, 113.7a).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceView {
    /// The source is in the zone it was expected to be in (or there is no source).
    Current,
    /// The source has left that zone: its last known information is used.
    LastKnown,
}

/// The result of the target recheck (CR 608.2b): the chosen targets split into the legal and
/// illegal ones. Both keep the order of [`StackEntry::targets`]; together they are exactly that
/// list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetCheck {
    /// The targets that are still legal.
    pub legal: Vec<TargetRecord>,
    /// The targets that are now illegal; the effect does not affect them.
    pub illegal: Vec<TargetRecord>,
}

impl TargetCheck {
    /// True iff at least one target was chosen and none is still legal (CR 608.2b): the spell
    /// or ability does not resolve. With no chosen target, false.
    #[must_use]
    pub fn all_illegal(&self) -> bool {
        self.legal.is_empty() && !self.illegal.is_empty()
    }
}

/// Where a spell that leaves the stack goes; every destination is its owner's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpellDestination {
    /// The owner's graveyard (CR 608.2n, 608.3e).
    Graveyard,
    /// Exile (CR 702.34a, 702.180a, 716.3d, 702.192a).
    Exile,
    /// The owner's hand (CR 702.27a).
    Hand,
    /// The owner's library, which is then shuffled (CR 721.3d).
    ShuffleIntoLibrary,
}

/// How a permanent spell enters the battlefield (CR 608.3a, 608.3c, 608.3f).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryMode {
    /// The player or object an Aura enters attached to (CR 608.3c); `None` otherwise.
    pub attach_to: Option<ChoiceTarget>,
    /// The spell is a copy and becomes a token permanent (CR 608.3f, 707.10f).
    pub as_token: bool,
}

/// Why a spell was exiled as it left the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExileReason {
    /// The flashback cost was paid (CR 702.34a).
    Flashback,
    /// The harmonize cost was paid (CR 702.180a).
    Harmonize,
    /// Cast as an Adventure (CR 716.3d).
    Adventure,
    /// A paradigm spell (CR 702.192a).
    Paradigm,
}

/// The final step the resolver took (CR 608.2n, 608.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FinalRoute {
    /// Put into its owner's graveyard.
    Graveyard,
    /// Exiled, and why.
    Exile(ExileReason),
    /// Shuffled into its owner's library (CR 721.3d).
    ShuffleIntoLibrary,
    /// Returned to its owner's hand (CR 702.27a).
    Hand,
    /// Became a permanent (CR 608.3a, 608.3c, 608.3f).
    Battlefield {
        /// It became a token permanent (a copy of a permanent spell, CR 608.3f).
        token: bool,
        /// What an Aura entered attached to (CR 608.3c).
        attached_to: Option<ChoiceTarget>,
    },
    /// A mutating creature spell merged with its target (CR 608.3d, 702.140c).
    Merged {
        /// The permanent it merged with.
        into: ObjectId,
    },
    /// An ability removed from the stack (CR 608.2n).
    AbilityCeased,
    /// The object left the stack by itself mid-resolution (CR 608.2m); the final step had
    /// nothing left to do.
    LeftTheStack,
}

/// Why a stack object did not resolve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NoResolveReason {
    /// The intervening "if" condition is false (CR 608.2a, 603.4).
    InterveningIfFalse,
    /// Every target is illegal (CR 608.2b, 608.3b).
    AllTargetsIllegal,
    /// The controller declined an optional triggered ability (CR 603.5).
    OptionalDeclined,
    /// Its definition can't be carried out and no smaller part of it could be left out. The
    /// object isn't countered (docs/DECISIONS.md "#412", point 9).
    NotCarriedOut,
}

/// The result of [`resolve_top`](super::resolve_top).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResolveOutcome {
    /// The stack was empty; nothing changed.
    EmptyStack,
    /// The top object resolved.
    Resolved {
        /// The stack object.
        object: ObjectId,
        /// Its final step.
        route: FinalRoute,
    },
    /// The top object was removed without resolving.
    DidNotResolve {
        /// The stack object.
        object: ObjectId,
        /// Why.
        reason: NoResolveReason,
        /// Where it went.
        route: FinalRoute,
    },
}
