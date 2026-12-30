// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The zone-change abilities that the events of one proposed batch have in common (REQ-NFR-009,
//! REQ-EVENT-001).
//!
//! Finding these abilities reads the whole board. Every event of a batch is judged before any of
//! them happens (CR 614.6, 616.1), so events that change nothing while they are judged all find
//! the same abilities, and one search serves all of them. The results are the ones a search for
//! each event gives.
use super::*;
use std::rc::Rc;

/// What the events of one batch find while the match does not change. Whatever changes the match
/// must call [`SharedRules::forget`].
#[derive(Default)]
pub(super) struct SharedRules {
    /// [`World::rules_for`] of [`EventKind::ZoneChange`].
    rules: Option<Rc<Vec<Rule>>>,
    /// Whether the destruction at a position of the batch is replaced (CR 614.8, 701.8a).
    destructions: BTreeMap<usize, bool>,
    /// How many destructions the next search judges, less one. It doubles, so that a batch needs
    /// few searches, but a batch whose events keep changing the match judges few in vain.
    ahead: usize,
}

impl SharedRules {
    /// The match has changed or is about to change: the next event searches again.
    pub(super) fn forget(&mut self) {
        *self = SharedRules::default();
    }

    /// The abilities that can replace a move of a permanent or of a spell, whichever it is. An
    /// object of another zone can bring its own ability along, so it needs its own search.
    pub(super) fn zone_change(&mut self, world: &World) -> Rc<Vec<Rule>> {
        Rc::clone(
            self.rules
                .get_or_insert_with(|| Rc::new(world.rules_for(EventKind::ZoneChange))),
        )
    }

    /// Whether something replaces the destruction at `position` of `batch`, so that the live
    /// zone-change abilities must not be applied to the move it contains.
    pub(super) fn destruction_replaced(
        &mut self,
        world: &World,
        batch: &[EventInstance],
        position: usize,
    ) -> Result<bool, Interrupt> {
        let destroys = |instance: &EventInstance| {
            matches!(
                instance.event(),
                GameEvent::ZoneChange {
                    cause: ZoneChangeCause::Destroy,
                    ..
                }
            )
        };
        if !batch.get(position).is_some_and(destroys) || self.zone_change(world).is_empty() {
            return Ok(false);
        }
        if let Some(&replaced) = self.destructions.get(&position) {
            return Ok(replaced);
        }
        let judged: Vec<_> = (position..batch.len())
            .filter(|&i| destroys(&batch[i]))
            .take(self.ahead.saturating_add(1))
            .collect();
        self.ahead = self.ahead.saturating_mul(2).saturating_add(1);
        let mut registry = world.replacements.clone();
        world.destruction_effects(&mut registry)?;
        if registry.is_empty() {
            self.destructions
                .extend(judged.into_iter().map(|i| (i, false)));
            return Ok(false);
        }
        // "Can't be regenerated" marks the shields as applied (CR 614.5, 701.19c); each instance
        // carries that itself.
        self.destructions.extend(world.clone().with_context(|ctx| {
            judged
                .into_iter()
                .map(|i| {
                    let replaced =
                        crate::replacement::destruction_is_replaced(ctx, &mut registry, &batch[i]);
                    (i, replaced)
                })
                .collect::<Vec<_>>()
        }));
        Ok(self.destructions.get(&position) == Some(&true))
    }
}
