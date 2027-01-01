// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Gives every id in a state another name (REQ-API-004, REQ-CORE-004).
//!
//! A determinized fork may not have the ids of cards that its player can't identify. They stand
//! in many places. So each type that is part of a state says for every one of its fields whether
//! it holds ids: [`rename_ids`] names all of them, and a new field without an answer doesn't
//! compile.

use fineprint_base::ids::{CardId, EffectId, LinkId, ObjectId, PlayerId, Timestamp};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

/// The new names. They must differ for ids that differ.
pub(crate) trait Names {
    /// The new name of an object.
    fn object(&mut self, id: ObjectId) -> ObjectId;
    /// The new name of a card.
    fn card(&mut self, id: CardId) -> CardId;
    /// The new value of a timestamp. The order must stay.
    fn timestamp(&mut self, stamp: Timestamp) -> Timestamp;
    /// A list, set or map begins or ends.
    fn group(&mut self) {}
    /// The object and card that stand for a hidden card in a remembered set, `nth` of which stood
    /// for one of the same zone before. `None` if the ids only get their new names. Which of
    /// several hidden cards were remembered, and which of them are still there, is as hidden as
    /// the cards are.
    fn remembered(
        &mut self,
        _nth: &mut BTreeMap<crate::zones::ZoneId, usize>,
        _object: ObjectId,
        _card: CardId,
    ) -> Option<(ObjectId, CardId)> {
        None
    }
}

/// The object ids that a sample gives to hidden objects start here, above all that a match can
/// issue.
pub(crate) const HIDDEN: u64 = 1 << 48;

/// A part of a state that can hold ids.
pub(crate) trait Rename {
    /// Replaces every id by its new name.
    fn rename(&mut self, to: &mut dyn Names);
}

impl Rename for ObjectId {
    fn rename(&mut self, to: &mut dyn Names) {
        *self = to.object(*self);
    }
}

impl Rename for CardId {
    fn rename(&mut self, to: &mut dyn Names) {
        *self = to.card(*self);
    }
}

impl Rename for Timestamp {
    fn rename(&mut self, to: &mut dyn Names) {
        *self = to.timestamp(*self);
    }
}

/// Types without ids that stand beside ids in a map or a tuple.
macro_rules! no_ids {
    ($($of:ty),* $(,)?) => {
        $(impl Rename for $of {
            fn rename(&mut self, _: &mut dyn Names) {}
        })*
    };
}

no_ids!(
    bool,
    u8,
    u32,
    u64,
    i64,
    usize,
    String,
    EffectId,
    LinkId,
    PlayerId,
    crate::zones::ZoneKind,
    crate::zones::OutsidePool,
    crate::layers::CopiableValues,
    crate::casting::CostAction,
    crate::turn::control::FollowUpId,
    fineprint_dsl::ability::ActivatedAbilityAST,
    fineprint_dsl::ability::CostAST,
    fineprint_dsl::ability::ReplacementAbilityAST,
    fineprint_dsl::ability::RuleKind,
    fineprint_dsl::ability::TargetSlotAST,
    fineprint_dsl::ability::TriggeredAbilityAST,
    fineprint_dsl::card::CardDefinitionDSL,
    fineprint_dsl::effect::Instruction,
    fineprint_dsl::effect::SpendAs,
    fineprint_dsl::expr::ObjectSelectorAST,
    fineprint_dsl::expr::PlayerSelectorAST,
);

impl<T: Rename> Rename for Option<T> {
    fn rename(&mut self, to: &mut dyn Names) {
        if let Some(value) = self {
            value.rename(to);
        }
    }
}

impl<T: Rename> Rename for Vec<T> {
    fn rename(&mut self, to: &mut dyn Names) {
        to.group();
        for value in self {
            value.rename(to);
        }
        to.group();
    }
}

impl<T: Rename> Rename for VecDeque<T> {
    fn rename(&mut self, to: &mut dyn Names) {
        to.group();
        for value in self {
            value.rename(to);
        }
        to.group();
    }
}

impl<T: Rename + Clone> Rename for Arc<T> {
    fn rename(&mut self, to: &mut dyn Names) {
        Arc::make_mut(self).rename(to);
    }
}

impl<T: Rename + Ord> Rename for BTreeSet<T> {
    fn rename(&mut self, to: &mut dyn Names) {
        to.group();
        let old = std::mem::take(self).into_iter();
        *self = old
            .map(|mut value| {
                value.rename(to);
                value
            })
            .collect();
        to.group();
    }
}

impl<K: Rename + Ord, V: Rename> Rename for BTreeMap<K, V> {
    fn rename(&mut self, to: &mut dyn Names) {
        to.group();
        let old = std::mem::take(self).into_iter();
        *self = old
            .map(|(mut key, mut value)| {
                key.rename(to);
                value.rename(to);
                (key, value)
            })
            .collect();
        to.group();
    }
}

impl<A: Rename, B: Rename> Rename for (A, B) {
    fn rename(&mut self, to: &mut dyn Names) {
        self.0.rename(to);
        self.1.rename(to);
    }
}

impl<A: Rename, B: Rename, C: Rename> Rename for (A, B, C) {
    fn rename(&mut self, to: &mut dyn Names) {
        self.0.rename(to);
        self.1.rename(to);
        self.2.rename(to);
    }
}

/// Implements [`Rename`] for a struct: `rename_ids!(Type { with ids } keep { without ids })`.
/// Every field has to be in one of the two lists.
macro_rules! rename_ids {
    ($of:ident (0)) => {
        impl $crate::rename::Rename for $of {
            fn rename(&mut self, to: &mut dyn $crate::rename::Names) {
                $crate::rename::Rename::rename(&mut self.0, to);
            }
        }
    };
    ($of:ident { $($field:ident),* $(,)? } keep { $($kept:ident),* $(,)? }) => {
        impl $crate::rename::Rename for $of {
            fn rename(&mut self, to: &mut dyn $crate::rename::Names) {
                let Self { $($field,)* $($kept: _,)* } = self;
                $($crate::rename::Rename::rename($field, to);)*
            }
        }
    };
}
pub(crate) use rename_ids;
