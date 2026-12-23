// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The determinized-fork procedure: classification, constrained pools, the component audit,
//! rejection sampling of identities and the permutation of free library positions
//! (REQ-API-004, REQ-CORE-004). The module documentation of [`super`] is the specification.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, ObjectId, PlayerId};
use fineprint_base::prng::Pcg64Dxsm;

use super::{FORK_SAMPLE_ATTEMPTS, ForkComponents, ForkContext, ForkError};
use crate::format::persona_intrigue;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind};

/// Per owner, `cardDefId` to a count.
type Counts = BTreeMap<PlayerId, BTreeMap<String, u64>>;

/// What the viewer can and cannot identify in the parent.
pub(super) struct Hidden {
    /// Per owner, the unknown slots (object and card) in ascending object id, then in
    /// component order for a merged permanent.
    pub(super) slots: BTreeMap<PlayerId, Vec<(ObjectId, CardId)>>,
    /// The cards of every unknown slot.
    pub(super) slot_cards: BTreeSet<CardId>,
    /// Per owner, the identified non-token objects per `cardDefId`.
    pub(super) identified: Counts,
}

/// Maps any lower-level error to [`ForkError::Internal`].
fn internal(e: impl std::fmt::Display) -> ForkError {
    ForkError::Internal(e.to_string())
}

/// The determinized fork for `viewer` (the module documentation of [`super`], steps 1-6).
pub(super) fn determinize(
    parent: &ForkComponents,
    viewer: PlayerId,
    salt: u64,
    ctx: &ForkContext,
    control: &crate::turn::PlayerControl,
    linked: &BTreeMap<CardId, super::CardDefinitionDSL>,
) -> Result<(ForkComponents, BTreeSet<CardId>), ForkError> {
    let mut players = parent.zones.players();
    players.sort_unstable();
    players.dedup();
    if !players.contains(&viewer) {
        return Err(ForkError::UnknownPlayer(viewer));
    }
    // 1. Classify.
    // Mirror the view projection without granting the viewer permanent knowledge.
    let subjects = control.viewing_players(viewer);
    let partner = crate::format::paired::partner(&parent.game, viewer);
    let mut hidden = classify(parent, &subjects, partner)?;
    // Linked slots consume one copy from this game's pool. They remain
    // unknown for LKI and digital-state cleanup, and confer no knowledge.
    hidden.slots.retain(|owner, slots| {
        slots.retain(|(_, card)| {
            let Some(def) = linked.get(card) else {
                return true;
            };
            let counts = hidden.identified.entry(*owner).or_default();
            *counts.entry(def.card_def_id.clone()).or_default() += 1;
            false
        });
        !slots.is_empty()
    });
    // 2. Pools, every owner before any sampling.
    let mut pools = Vec::with_capacity(hidden.slots.len());
    for (&owner, slots) in &hidden.slots {
        let (agendas, deck): (Vec<_>, Vec<_>) = slots
            .iter()
            .copied()
            .partition(|&(id, _)| is_agenda_slot(parent, id));
        for (slots, agenda) in [(deck, false), (agendas, true)] {
            if !slots.is_empty() {
                let pool = pool_for(owner, slots.len(), viewer, &hidden, ctx, agenda)?;
                pools.push((slots, pool));
            }
        }
    }
    let library_plans = plan_libraries(parent, &subjects, &players)?;
    // 4. Reseed.
    let mut prng = parent.game.prng().fork(salt);
    let mut child = parent.clone();
    // 3. Audit, applied to the fork only (the parent is borrowed).
    drop_resampled_lki(&mut child, &hidden);
    // 5. Identities.
    for (&card, def) in linked {
        if hidden.slot_cards.contains(&card) {
            child.defs.insert(card, def.clone());
        }
    }
    for (slots, pool) in &pools {
        let chosen = rejection_sample(&mut prng, pool, slots.len(), FORK_SAMPLE_ATTEMPTS, |c| {
            accept(c, pool, slots.len(), ctx)
        })?;
        for (&(_, card), def_id) in slots.iter().zip(chosen) {
            let def = ctx
                .catalog
                .get(&def_id)
                .cloned()
                .ok_or_else(|| ForkError::UnknownCardDef(def_id.clone()))?;
            child.defs.insert(card, def);
        }
    }
    // 6. Positions.
    for plan in library_plans {
        permute_library(&mut child, plan, &mut prng)?;
    }
    *child.game.prng_mut() = prng;
    Ok((child, hidden.slot_cards))
}

/// Step 1: the unknown slots and the identified counts. Reads `defs` of identified cards only.
fn classify(
    parent: &ForkComponents,
    subjects: &BTreeSet<PlayerId>,
    partner: Option<PlayerId>,
) -> Result<Hidden, ForkError> {
    let mut ids = parent.zones.all_object_ids();
    ids.sort_unstable();
    let mut hidden = Hidden {
        slots: BTreeMap::new(),
        slot_cards: BTreeSet::new(),
        identified: BTreeMap::new(),
    };
    let markers = parent.events.markers();
    for id in ids {
        let Some(record) = parent.zones.object(id).copied() else {
            continue;
        };
        for card in super::physical_cards(&record, &parent.permanents) {
            let known = partner.is_some_and(|p| record.zone == ZoneId::Hand(p))
                || super::identifies_card(
                    &parent.knowledge,
                    &parent.permanents,
                    record,
                    card,
                    subjects,
                );
            let token = markers.is_token(card);
            if known {
                if token {
                    continue;
                }
                if let Some(def) = parent.defs.get(&card) {
                    let n = hidden
                        .identified
                        .entry(record.owner)
                        .or_default()
                        .entry(def.card_def_id.clone())
                        .or_default();
                    *n = n.saturating_add(1);
                }
            } else {
                if token {
                    return Err(ForkError::Internal(format!(
                        "object {} is an unidentified token and has no deck list entry",
                        id.get()
                    )));
                }
                hidden
                    .slots
                    .entry(record.owner)
                    .or_default()
                    .push((id, card));
                hidden.slot_cards.insert(card);
            }
        }
    }
    Ok(hidden)
}

/// CR 702.106a, 905.4a: a face-down object in the command zone is a card that names cards
/// secretly. It never belongs to the deck the other unknown slots are drawn from.
fn is_agenda_slot(parent: &ForkComponents, id: ObjectId) -> bool {
    parent
        .zones
        .object(id)
        .is_some_and(|o| o.zone == ZoneId::Command && o.face_down)
}

/// Step 2: the constrained multiset of `owner`, who has `needed` unknown slots of one kind:
/// `agenda` slots, or slots of the deck.
fn pool_for(
    owner: PlayerId,
    needed: usize,
    viewer: PlayerId,
    hidden: &Hidden,
    ctx: &ForkContext,
    agenda: bool,
) -> Result<BTreeMap<String, u64>, ForkError> {
    let exact = owner == viewer || ctx.deck_lists_open;
    let list = if exact {
        ctx.deck_lists
            .get(&owner)
            .ok_or(ForkError::MissingDeckList(owner))?
    } else {
        ctx.prior
            .lists
            .get(&owner)
            .ok_or(ForkError::MissingPrior(owner))?
    };
    if let Some(missing) = list.keys().find(|d| !ctx.catalog.contains_key(*d)) {
        return Err(ForkError::UnknownCardDef(missing.clone()));
    }
    let empty = BTreeMap::new();
    let known = hidden.identified.get(&owner).unwrap_or(&empty);
    if exact
        && known
            .iter()
            .any(|(d, &n)| u64::from(list.get(d).copied().unwrap_or(0)) < n)
    {
        return Err(ForkError::DeckListMismatch(owner));
    }
    let pool: BTreeMap<String, u64> = list
        .iter()
        .filter(|(d, _)| {
            ctx.catalog.get(*d).is_some_and(|def| {
                if agenda {
                    persona_intrigue::secret_names(def) > 0
                } else {
                    !persona_intrigue::supplementary(def)
                }
            })
        })
        .map(|(d, &n)| {
            let left = u64::from(n).saturating_sub(known.get(d).copied().unwrap_or(0));
            (d.clone(), left)
        })
        .filter(|&(_, n)| n > 0)
        .collect();
    let available = pool.values().fold(0u64, |a, &n| a.saturating_add(n));
    let needed_u64 = u64::try_from(needed).unwrap_or(u64::MAX);
    if available < needed_u64 {
        return Err(ForkError::PoolTooSmall {
            owner,
            needed,
            available: usize::try_from(available).unwrap_or(usize::MAX),
        });
    }
    Ok(pool)
}

/// Step 3 (S8): a last-known-information record whose card is an unknown slot carries that
/// card's true evaluated characteristics, so it is removed from the fork's store. The predicate
/// reads only the SET of unknown-slot cards (never their `defs`, S7); records of every other
/// card are kept unchanged (S4). Never fails.
fn drop_resampled_lki(child: &mut ForkComponents, hidden: &Hidden) {
    child
        .lki
        .retain(|record| !hidden.slot_cards.contains(&record.card()));
}

/// One candidate draw: `needed` `cardDefId`s sampled sequentially without replacement from
/// `pool` (the module documentation of [`super`], step 5).
pub(crate) fn draw_candidate(
    prng: &mut Pcg64Dxsm,
    pool: &BTreeMap<String, u64>,
    needed: usize,
) -> Vec<String> {
    let mut remaining: Vec<(&String, u64)> = pool
        .iter()
        .filter(|&(_, &n)| n > 0)
        .map(|(d, &n)| (d, n))
        .collect();
    let mut out = Vec::with_capacity(needed);
    for _ in 0..needed {
        let distinct = remaining.iter().filter(|&&(_, n)| n > 0).count();
        let total = remaining
            .iter()
            .fold(0u64, |a, &(_, n)| a.saturating_add(n));
        if total == 0 {
            break;
        }
        // `total >= 1`, so `next_bounded` always returns a value.
        let pick = if distinct <= 1 {
            0
        } else {
            prng.next_bounded(total).unwrap_or(0)
        };
        let mut acc = 0u64;
        for entry in &mut remaining {
            if entry.1 == 0 {
                continue;
            }
            acc = acc.saturating_add(entry.1);
            if pick < acc {
                entry.1 -= 1;
                out.push(entry.0.clone());
                break;
            }
        }
    }
    out
}

/// The rejection predicate (step 5): exactly `needed` entries, each in the catalog and in
/// `pool`, none used more often than `pool` allows.
pub(super) fn accept(
    candidate: &[String],
    pool: &BTreeMap<String, u64>,
    needed: usize,
    ctx: &ForkContext,
) -> bool {
    if candidate.len() != needed {
        return false;
    }
    let mut used: BTreeMap<&String, u64> = BTreeMap::new();
    for d in candidate {
        if !ctx.catalog.contains_key(d) {
            return false;
        }
        let n = used.entry(d).or_default();
        *n = n.saturating_add(1);
    }
    used.iter()
        .all(|(d, &n)| pool.get(*d).is_some_and(|&max| n <= max))
}

/// Rejection sampling: draws candidates until `accept` holds, at most `budget` times.
///
/// # Errors
/// [`ForkError::Unsatisfiable`] when the budget is exhausted.
pub(super) fn rejection_sample(
    prng: &mut Pcg64Dxsm,
    pool: &BTreeMap<String, u64>,
    needed: usize,
    budget: u32,
    accept: impl Fn(&[String]) -> bool,
) -> Result<Vec<String>, ForkError> {
    for _ in 0..budget {
        let candidate = draw_candidate(prng, pool, needed);
        if accept(&candidate) {
            return Ok(candidate);
        }
    }
    Err(ForkError::Unsatisfiable)
}

/// The permutation plan of one library: P's live position entries and the free objects.
pub(super) struct LibraryPlan {
    owner: PlayerId,
    /// The pinned positions and the original holders of that knowledge.
    known: BTreeMap<usize, ObjectId>,
    holders: Vec<(PlayerId, usize, ObjectId)>,
    /// The free indices, ascending.
    free_indices: Vec<usize>,
    /// The free objects, ascending object id.
    free_objects: Vec<ObjectId>,
    /// The library length.
    len: usize,
}

/// The plans of every library with at least two free objects (owner ascending). A P position
/// entry naming an object P cannot identify is [`ForkError::Internal`].
fn plan_libraries(
    parent: &ForkComponents,
    subjects: &BTreeSet<PlayerId>,
    players: &[PlayerId],
) -> Result<Vec<LibraryPlan>, ForkError> {
    let mut plans = Vec::new();
    for &owner in players {
        let library = parent.zones.contents(ZoneId::Library(owner));
        let mut known = BTreeMap::new();
        let mut holders = Vec::new();
        for &subject in subjects {
            for (index, id) in parent
                .knowledge
                .position_known(&parent.zones, subject, owner)
            {
                known.insert(index, id);
                holders.push((subject, index, id));
            }
        }
        let mut free_indices = Vec::new();
        let mut free_objects = Vec::new();
        for (i, &id) in library.iter().enumerate() {
            if !known.contains_key(&i) {
                free_indices.push(i);
                free_objects.push(id);
            }
        }
        if free_objects.len() < 2 {
            continue;
        }
        for &(viewer, _, id) in &holders {
            let identified = parent
                .knowledge
                .can_identify(&parent.zones, viewer, id)
                .map_err(internal)?;
            if !identified {
                return Err(ForkError::Internal(format!(
                    "a position entry names object {} without identity knowledge",
                    id.get()
                )));
            }
        }
        free_objects.sort_unstable();
        plans.push(LibraryPlan {
            owner,
            known,
            holders,
            free_indices,
            free_objects,
            len: library.len(),
        });
    }
    Ok(plans)
}

/// Step 6 for one library: shuffle the free objects into the free indices, rebuild the order
/// with same-zone moves, clear every viewer's entries and restore only those in the effective view to their original holders.
fn permute_library(
    child: &mut ForkComponents,
    plan: LibraryPlan,
    prng: &mut Pcg64Dxsm,
) -> Result<(), ForkError> {
    let LibraryPlan {
        owner,
        known,
        holders,
        free_indices,
        mut free_objects,
        len,
    } = plan;
    prng.shuffle(&mut free_objects);
    let placed: BTreeMap<usize, ObjectId> = free_indices.into_iter().zip(free_objects).collect();
    let mut target = Vec::with_capacity(len);
    for i in 0..len {
        let id = known
            .get(&i)
            .or_else(|| placed.get(&i))
            .copied()
            .ok_or_else(|| ForkError::Internal(format!("library index {i} unplaced")))?;
        target.push(id);
    }
    for id in target {
        let face_down = child
            .zones
            .object(id)
            .map(|r| r.face_down)
            .ok_or_else(|| ForkError::Internal(format!("object {} vanished", id.get())))?;
        let req = MoveRequest {
            position: Position::Bottom,
            face_down,
            ..MoveRequest::new(ZoneKind::Library)
        };
        child
            .zones
            .move_object(&mut child.ids, id, req)
            .map_err(internal)?;
    }
    child
        .knowledge
        .shuffle_library(&child.zones, owner, &[])
        .map_err(internal)?;
    for (viewer, index, id) in holders {
        child
            .knowledge
            .set_position_known(&child.zones, viewer, owner, index, id)
            .map_err(internal)?;
    }
    Ok(())
}
