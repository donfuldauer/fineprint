// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a reversed casting or activation leaves in place (REQ-CORE-005, REQ-CAST-001, CR 734.1):
//! which payments touched a library, and how they are carried over to the restored state.

use super::*;
use crate::choice::ChoiceTrace;
use crate::events::Outcome;
use crate::zones::{ObjectRecord, ZoneId};
use std::sync::Arc;

/// The last mana ability that was activated, with the answers given meanwhile. It may have to stay
/// in place when a casting or activation is reversed.
#[derive(Debug)]
pub(in crate::api::host) struct KeptMana {
    player: PlayerId,
    source: ObjectId,
    name: String,
    output: Option<usize>,
    trace: ChoiceTrace,
}

/// The card of a reversed spell while what stays in place happens again (CR 734.1).
struct SetAside {
    record: ObjectRecord,
    /// How many cards of its zone were below it. Only the order of a graveyard needs it.
    below: usize,
    library: (Vec<ObjectId>, Vec<BTreeMap<usize, ObjectId>>),
}

impl World {
    /// CR 734.1. Runs a payment and reports from what happened, not from what was asked for,
    /// whether it moved a card to a library, moved one from a library to a zone other than the
    /// stack, shuffled a library or revealed a card in one. Replacements of a cost can do each.
    pub(super) fn watching_library(
        &mut self,
        run: impl FnOnce(&mut Self) -> Result<Result<ManaActivation, PayError>, Interrupt>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let mark = self.events.log().len() as u64;
        let outer = self.play.hooks.library_touched.replace(false);
        let result = run(self);
        let noted = std::mem::replace(&mut self.play.hooks.library_touched, outer);
        let touched = noted == Some(true) || self.moved_library_cards_since(mark);
        if touched {
            self.note_library_touched();
        }
        let mut paid = result?;
        if let Ok(done) = &mut paid {
            done.library_touching = touched;
        }
        Ok(paid)
    }

    /// Notes a shuffle, or a reveal of a library card, for [`World::watching_library`]. Does
    /// nothing outside a payment.
    pub(in crate::api) fn note_library_touched(&mut self) {
        if let Some(touched) = &mut self.play.hooks.library_touched {
            *touched = true;
        }
    }

    fn moved_library_cards_since(&self, mark: u64) -> bool {
        let batches = self.events.log().batches_since(mark);
        batches.iter().flat_map(|b| &b.events).any(|e| {
            let Outcome::ZoneChange(m) = e.outcome else {
                return false;
            };
            let (from, to) = (m.from.kind(), m.to.kind());
            m.from != m.to
                && (to == ZoneKind::Library || (from == ZoneKind::Library && to != ZoneKind::Stack))
        })
    }

    /// Activates a mana ability and keeps the answers given meanwhile, for the case that a
    /// reversal leaves it in place.
    pub(super) fn resolve_mana(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        player: PlayerId,
        source: ObjectId,
        name: &str,
        output: Option<usize>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let (result, trace) = ctx.capture(|ctx| {
            self.watching_library(|w| w.resolve_mana_steps(ctx, player, source, name, output))
        });
        let paid = result?;
        if paid.is_ok() {
            self.play.hooks.kept_mana = Some(Arc::new(KeptMana {
                player,
                source,
                name: name.to_owned(),
                output,
                trace,
            }));
        }
        Ok(paid)
    }

    /// CR 734.1. Carries over one payment that is not reversed: a mana ability is activated
    /// again, the moves of a cost item are made again. `before` and `after` are the states around
    /// it. Both are independent of the reversible payments made before it.
    pub(in crate::api::host) fn carry_payment(&mut self, before: &World, after: &World) {
        // The spell was on the stack meanwhile, not in the zone it was cast from: nothing that
        // happens again may find it there.
        let cast = self.set_aside_cast(before);
        self.play.hooks.set_aside = cast.is_some();
        if !self.repeat_mana_abilities(before, after) {
            self.repeat_cost_item(before, after);
        }
        self.play.hooks.set_aside = false;
        self.play.hooks.kept_mana = None;
        if let Some(cast) = cast {
            self.return_cast(cast);
        }
    }

    fn set_aside_cast(&mut self, before: &World) -> Option<SetAside> {
        let id = before
            .zones
            .contents(ZoneId::Stack)
            .into_iter()
            .find_map(|spell| {
                let card = before.zones.object(spell)?.card;
                let id = self.zones.object_of_card(card)?;
                (self.zones.object(id)?.zone != ZoneId::Stack).then_some(id)
            })?;
        let zone = self.zones.object(id)?.zone;
        let pile = self.zones.contents(zone);
        let below = pile.iter().rev().position(|&card| card == id)?;
        let record = self.zones.set_aside(id)?;
        Some(SetAside {
            record,
            below,
            library: self.library_state(record.owner),
        })
    }

    fn return_cast(&mut self, cast: SetAside) {
        let SetAside { record, below, .. } = cast;
        let owner = record.owner;
        let position = match record.zone {
            // It lies where it was, on the same cards.
            ZoneId::Graveyard(_) => {
                let now = self.zones.contents(record.zone).len();
                Position::Index(now.saturating_sub(below))
            }
            _ => Position::Top,
        };
        let library = matches!(record.zone, ZoneId::Library(_));
        let changed = library && self.library_state(owner) != cast.library;
        self.zones.put_back(record, position);
        // The card shifted every position that was learned without it.
        if changed && let Err(e) = self.play.knowledge.on_library_changed(&self.zones, owner) {
            self.play.error = Some(failure(format!("reversed cast: {e:?}")));
        }
        self.prune_keyword_links();
    }

    /// Activates again the mana abilities that were activated between `before` and `after`.
    fn repeat_mana_abilities(&mut self, before: &World, after: &World) -> bool {
        let mut any = false;
        for ((id, key), uses) in &after.play.used_game {
            let used = before.play.used_game.get(&(*id, key.clone()));
            let player = before.permanents.get(*id).map(|perm| perm.controller());
            let player = player.or_else(|| Some(before.zones.object(*id)?.owner));
            let Some(player) = player.filter(|_| used.copied().unwrap_or_default() < *uses) else {
                continue;
            };
            any = true;
            let name = self.ability_with_uses(*id, key).0;
            // What the player chose then is chosen again, as long as the questions are the same.
            let kept = after.play.hooks.kept_mana.as_ref();
            let kept = kept.filter(|kept| kept.source == *id && kept.name == name);
            let same = kept.is_some_and(|kept| {
                let again = kept.trace.replay(|ctx| {
                    self.activate_mana_atomically(ctx, kept.player, *id, &name, kept.output)
                });
                matches!(again, Ok(Ok(_)))
            });
            if !same && self.activate_mana_ability(player, *id, &name).is_err() {
                self.play.error = Some(failure(
                    "durable mana activation could not be restored".into(),
                ));
            }
        }
        any
    }

    /// Makes the events of one cost item happen again. Replacements were applied to them already,
    /// so none applies now (CR 614.5).
    fn repeat_cost_item(&mut self, before: &World, after: &World) {
        let mut found: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        for batch in after
            .events
            .log()
            .batches_since(before.events.log().len() as u64)
        {
            let mut moves = Vec::new();
            let mut others = Vec::new();
            let mut arrivals = Vec::new();
            for event in &batch.events {
                let (Outcome::ZoneChange(m), GameEvent::ZoneChange { request, cause, .. }) =
                    (&event.outcome, event.instance.event())
                else {
                    others.push(event.instance.event().clone());
                    continue;
                };
                // The same card, if it is still where it was moved from.
                let object = found.get(&m.old).copied().or_else(|| {
                    let card = before.zones.object(m.old)?.card;
                    self.zones.object_of_card(card)
                });
                let there =
                    |id: &ObjectId| self.zones.object(*id).is_some_and(|o| o.zone == m.from);
                let Some(object) = object.filter(there) else {
                    continue;
                };
                arrivals.extend(self.zones.object(object).map(|o| (m.new, o.card)));
                moves.push(GameEvent::ZoneChange {
                    object,
                    request: request.clone(),
                    cause: *cause,
                });
            }
            let restored = self.clone();
            let all = moves.iter().cloned().chain(others).collect();
            if self.execute(all).is_err() {
                // Something else in the batch depends on a payment that is reversed.
                *self = restored;
                if let Err(e) = self.execute(moves) {
                    self.play.error = Some(e);
                    return;
                }
            }
            for (new, card) in arrivals {
                found.extend(self.zones.object_of_card(card).map(|id| (new, id)));
            }
        }
        self.repeat_shuffles(before, after);
    }

    /// Gives a library that was shuffled the order it had afterwards. The generator goes on from
    /// there, so nothing drawn from it comes twice.
    fn repeat_shuffles(&mut self, before: &World, after: &World) {
        if before.game.prng() == after.game.prng() {
            return;
        }
        *self.game.prng_mut() = after.game.prng().clone();
        for player in self.zones.players() {
            let card = |world: &World, id| world.zones.object(id).map(|o| o.card);
            let mut now: BTreeMap<_, _> = self
                .library(player)
                .into_iter()
                .filter_map(|id| Some((card(self, id)?, id)))
                .collect();
            let old = self.library(player);
            let order: Vec<ObjectId> = after
                .library(player)
                .into_iter()
                .filter_map(|id| now.remove(&card(after, id)?))
                .collect();
            // Cards that only this library holds would have to be placed by guessing.
            if order == old || !now.is_empty() {
                continue;
            }
            let shuffled = self
                .set_library(player, order)
                .and_then(|()| self.library_shuffled(player));
            if let Err(e) = shuffled {
                self.play.error = Some(e);
            }
        }
    }
}
