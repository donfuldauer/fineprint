// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Determinization of the supplementary planar, scheme, venue and device decks (REQ-API-004,
//! CR 901.4, CR 904.4, CR 718.2). Their face-down cards are not objects, so
//! [`crate::fork`] never sees them.
//!
//! A card every player saw go to the bottom keeps its identity and position. Every other card
//! is hidden: its identity is drawn from the owner's remaining list (the viewer's own deck, or
//! any deck with open lists) or from the supplementary entries of the host prior, and its slot
//! in the fork does not depend on the parent's order. A prior too small for the deck leaves
//! those cards without a definition: they stay unavailable to the search.
use super::*;

/// Per owner, `cardDefId` to believed copies of supplementary cards.
type Lists = BTreeMap<PlayerId, BTreeMap<String, u32>>;

/// Moves the supplementary entries out of the prior, which then describes main decks only.
pub(super) fn split_prior(format: &crate::format::FormatConfig, ctx: &mut ForkContext) -> Lists {
    let carnival = crate::format::ext_carnival::enabled(format);
    if !carnival
        && !crate::format::world_tour::enabled(format)
        && !crate::format::raid_boss::enabled(format)
    {
        return Lists::new();
    }
    let catalog = &ctx.catalog;
    let mut out = Lists::new();
    for (&owner, list) in &mut ctx.prior.lists {
        list.retain(|name, &mut count| {
            let supplementary = catalog.get(name).is_some_and(|d| {
                if carnival {
                    crate::format::ext_carnival::supplementary(d)
                } else {
                    matches!(
                        d.layout,
                        fineprint_dsl::card::LayoutBehavior::Planar
                            | fineprint_dsl::card::LayoutBehavior::Scheme
                    )
                }
            });
            if supplementary {
                out.entry(owner).or_default().insert(name.clone(), count);
            }
            !supplementary
        });
    }
    out
}

/// The two piles a deck can hold have different backs (CR 718.1), so the pile of a face-down
/// card is public. One list stores both: only the order within a pile has a meaning.
fn pile(world: &World, card: CardId) -> usize {
    usize::from(
        world
            .defs
            .get(&card)
            .is_some_and(crate::format::ext_carnival::device),
    )
}

/// The hidden cards of one deck and, per pile, the cards that take their slots, bottom first.
struct Fill {
    hidden: BTreeSet<CardId>,
    cards: [Vec<CardId>; 2],
}

/// The sampled layout of every supplementary deck.
pub(super) struct Decks(BTreeMap<PlayerId, Fill>);

impl Decks {
    /// Replaces the hidden order in `world`, whose definitions are still those of the parent.
    /// Identified cards, including those an unfinished action already turned up, keep their
    /// place within their pile.
    pub(super) fn apply(&self, world: &mut World) {
        let mut decks = std::mem::take(&mut world.play.variants.decks);
        for (owner, deck) in &mut decks {
            let Some(fill) = self.0.get(owner) else {
                // The owner left during the unfinished action. Expose no order.
                deck.sort_unstable();
                continue;
            };
            let mut next = fill.cards.each_ref().map(|cards| cards.iter().copied());
            let mut piles = [Vec::new(), Vec::new()];
            for &card in deck.iter() {
                let pile = pile(world, card);
                let placed = if fill.hidden.contains(&card) {
                    next[pile].next()
                } else {
                    Some(card)
                };
                piles[pile].extend(placed);
            }
            *deck = piles.concat();
        }
        world.play.variants.decks = decks;
    }
}

/// Resamples the hidden cards of every supplementary deck of `world`, the sampled copy of
/// `live`, with its forked PRNG: owners ascending, then piles, then cards by ascending id. The
/// cards in `shown` were turned up by an unfinished resolution and are not hidden.
pub(super) fn sample(
    world: &mut World,
    live: &World,
    viewer: PlayerId,
    prior: &Lists,
    ctx: &ForkContext,
    shown: &BTreeSet<CardId>,
) -> Decks {
    let mut decks = BTreeMap::new();
    for (&owner, deck) in &live.play.variants.decks {
        let mut cards: Vec<CardId> = deck
            .iter()
            .copied()
            .filter(|card| !live.play.variants.seen.contains(card) && !shown.contains(card))
            .collect();
        cards.sort_unstable();
        let mut sizes = [0usize; 2];
        for &card in &cards {
            sizes[pile(live, card)] += 1;
        }
        let hidden = cards.iter().copied().collect();
        let devices = cards.split_off(sizes[0]);
        let cards = [cards, devices];
        let exact = owner == viewer || ctx.deck_lists_open;
        // Every card that left the deck did so in public, so the owner's list and the public
        // history determine the remaining cards.
        let catalog: BTreeMap<String, CardDefinitionDSL> = if exact {
            cards
                .iter()
                .flatten()
                .filter_map(|card| live.defs.get(card))
                .map(|d| (d.card_def_id.clone(), d.clone()))
                .collect()
        } else {
            prior
                .get(&owner)
                .into_iter()
                .flat_map(|list| list.keys())
                .filter_map(|name| Some((name.clone(), ctx.catalog.get(name)?.clone())))
                .collect()
        };
        let pool = if exact {
            let mut pool = BTreeMap::<String, u64>::new();
            for def in cards
                .iter()
                .flatten()
                .filter_map(|card| live.defs.get(card))
            {
                *pool.entry(def.card_def_id.clone()).or_default() += 1;
            }
            pool
        } else {
            prior_pool(live, owner, prior, &hidden)
        };
        for (pile, cards) in cards.iter().enumerate() {
            let pool: BTreeMap<String, u64> = pool
                .iter()
                .filter(|(name, _)| {
                    catalog.get(*name).is_some_and(|d| {
                        usize::from(crate::format::ext_carnival::device(d)) == pile
                    })
                })
                .map(|(name, &n)| (name.clone(), n))
                .collect();
            let available = pool.values().fold(0u64, |a, &n| a.saturating_add(n));
            let chosen = if u64::try_from(cards.len()).is_ok_and(|n| n <= available) {
                crate::fork::draw_candidate(world.game.prng_mut(), &pool, cards.len())
            } else {
                Vec::new()
            };
            let defs = Arc::make_mut(&mut world.defs);
            for (index, card) in cards.iter().enumerate() {
                match chosen.get(index).and_then(|name| catalog.get(name)) {
                    Some(def) => defs.insert(*card, def.clone()),
                    None => defs.remove(card),
                };
            }
        }
        decks.insert(owner, Fill { hidden, cards });
    }
    let decks = Decks(decks);
    // The piles of the parent, not of the new identities, give the slots.
    let sampled = std::mem::replace(&mut world.defs, Arc::clone(&live.defs));
    decks.apply(world);
    world.defs = sampled;
    decks
}

/// The host's estimate of `owner`'s deck less the cards everyone has seen from it.
fn prior_pool(
    live: &World,
    owner: PlayerId,
    prior: &Lists,
    hidden: &BTreeSet<CardId>,
) -> BTreeMap<String, u64> {
    let mut pool: BTreeMap<String, u64> = prior
        .get(&owner)
        .into_iter()
        .flatten()
        .map(|(name, &n)| (name.clone(), u64::from(n)))
        .collect();
    let deck = live.play.variants.decks.get(&owner).into_iter().flatten();
    let objects = residences(live);
    let left = objects
        .iter()
        .filter(|(card, o)| o.owner == owner && !live.events.markers().is_token(**card))
        .filter(|(_, o)| !o.face_down && o.zone.kind().is_public())
        .map(|(card, _)| card);
    for card in deck.filter(|card| !hidden.contains(card)).chain(left) {
        if let Some(n) = live
            .printed_card(*card)
            .and_then(|d| pool.get_mut(&d.card_def_id))
        {
            *n = n.saturating_sub(1);
        }
    }
    pool
}

#[cfg(test)]
#[path = "supplements_tests.rs"]
mod tests;
