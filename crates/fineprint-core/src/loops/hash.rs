// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The rules-relevant Merkle hash of the loop detector (REQ-LOOP-001 item 1, REQ-NFR-006).
//!
//! **Layout** (names fixed here; not a golden-hash contract). Every payload is a canonical
//! encoding (`fineprint_base::encode`):
//!
//! - `/game/prng`: the `Pcg64Dxsm` (32 bytes);
//! - `/game/turn/number`: `u64`; `/game/turn/active_player`, `/game/turn/priority_player`:
//!   `Option<PlayerId>`; `/game/turn/order`: `Vec<PlayerId>`;
//! - `/game/players/<id>/life`: `i64`; `/game/players/<id>/counters`:
//!   `BTreeMap<String, i64>`; `/game/players/<id>/designations`:
//!   `BTreeMap<String, DesignationValue>`, where `<id>` is `Label::index(id)`;
//! - `/game/timestamp_order`: the timestamp ledger with every timestamp replaced by its dense
//!   rank (see below): `put_len` of the entry count, then the object entries (tag `0`, object
//!   id, rank), the counter entries (tag `1`, holder, kind, rank) and the sticker entries
//!   (tag `2`, host, sticker number, rank), each group in ascending key order. Entries of
//!   objects that no longer exist are omitted when the host lists its objects;
//! - `/game/effects`: `put_len` of the effect count, then per effect in ascending `EffectId`
//!   order: the dense rank of its id, its source, controller, the rank of its timestamp, the
//!   layer tag, `is_cda`, its origin (`Static` `0` + `Option` of the rank of `granted_at`;
//!   `Resolved` `1`), its affected set and its modification (both in the `crate::layers`
//!   encoding), and the rank of its `SameAsLayer` anchor as an `Option<u64>`;
//! - `/game/generators`: `put_len` of the link count, then per link in ascending `EffectId`
//!   order the rank of the effect id and the `GeneratingAbility` (canonical encoding);
//! - `/host/<name>`: each host component's payload, verbatim (`Label::name(name)`).
//!
//! **Excluded** (monotonic bookkeeping, SRS 12.1 item 1): every `/ids/*` generator value, the
//! absolute timestamp numbers and the absolute `EffectId` numbers (replaced by dense ranks),
//! and the history ledger (docs/DECISIONS.md "#77 FP-075 — History ledger in the loop hash").
//!
//! **Dense ranks.** The timestamp universe is every timestamp the ledger stores plus every
//! effect's timestamp and `granted_at`; its distinct values sorted ascending get ranks
//! `0, 1, 2, ...`, so equal timestamps keep equal ranks and the relative order is kept exactly.
//! The effect-id universe is every registered effect id plus every generator key; ranked the
//! same way. Shifting every timestamp (or every effect id) by a constant leaves every rank, and
//! so the hash, unchanged; swapping two timestamps swaps their ranks and changes the hash.
//!
//! Integer arithmetic and ordered containers only; no I/O (REQ-CORE-006).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::{CanonicalEncode, encode_to_vec, put_len, put_variant};
use fineprint_base::hash::{ComponentPath, Digest, Label, MerkleTree};
use fineprint_base::ids::{EffectId, Timestamp};
use fineprint_dsl::ability::Layer;

use super::{LoopComponents, LoopError};
use crate::layers::{Affected, CounterHolder, EffectOrigin, effect_links};
use fineprint_base::ids::ObjectId;
type ObjectRanks = BTreeMap<ObjectId, ObjectId>;
use crate::state::GameState;

/// The leaves of the rules-relevant tree: path to payload, ascending path order.
pub(super) type Leaves = BTreeMap<ComponentPath, Vec<u8>>;

/// `/a/b/...` built from named labels.
fn named(names: &[&str]) -> ComponentPath {
    ComponentPath::new(names.iter().map(|n| Label::name(n)).collect())
}

/// The stable one-byte tag of a layer (the same table as the `crate::layers` encoding).
pub(super) fn layer_tag(layer: Layer) -> u8 {
    match layer {
        Layer::L1a => 0,
        Layer::L1b => 1,
        Layer::L2 => 2,
        Layer::L3 => 3,
        Layer::L4 => 4,
        Layer::L5 => 5,
        Layer::L6 => 6,
        Layer::L7a => 7,
        Layer::L7b => 8,
        Layer::L7c => 9,
        Layer::L7d => 10,
    }
}

/// Dense ranks of the distinct values of `universe`: the smallest gets `0`.
fn dense_ranks<T: Ord + Copy>(universe: BTreeSet<T>) -> BTreeMap<T, u64> {
    universe.into_iter().zip(0u64..).collect()
}

/// The rank of `key` in `ranks`. Every key looked up was put into the universe first, so the
/// fallback `u64::MAX` is never written; it keeps the code panic-free.
fn rank_of<T: Ord>(ranks: &BTreeMap<T, u64>, key: &T) -> u64 {
    ranks.get(key).copied().unwrap_or(u64::MAX)
}

/// `Ok` if `name` is a valid host component name: non-empty and without `/`.
pub(super) fn check_name(name: &str) -> Result<(), LoopError> {
    if name.is_empty() || name.contains('/') {
        Err(LoopError::InvalidComponentName(name.to_owned()))
    } else {
        Ok(())
    }
}

/// Whether the ledger entry of object `id` counts. The ledger keeps the entries of objects that
/// no longer exist, and with them a loop that replaces an object each time would never repeat
/// (CR 104.4b, 400.7). `ranks` holds every existing object; empty means they are unknown.
fn exists(ranks: &ObjectRanks, id: ObjectId) -> bool {
    ranks.is_empty() || ranks.contains_key(&id)
}

/// [`exists`] for the holder of a counter.
fn holder_exists(ranks: &ObjectRanks, holder: CounterHolder) -> bool {
    match holder {
        CounterHolder::Object(id) => exists(ranks, id),
        CounterHolder::Player(_) => true,
    }
}

/// The timestamp ranks of `game`: the ledger's timestamps (of existing objects) and every
/// effect's timestamp and granting timestamp (module documentation; relative timestamp order,
/// SRS 12.1 item 1).
fn timestamp_ranks(game: &GameState, ranks: &ObjectRanks) -> BTreeMap<Timestamp, u64> {
    let mut universe: BTreeSet<Timestamp> = BTreeSet::new();
    let entries = game.timestamps().entries();
    let objects = entries.objects.iter();
    universe.extend(objects.filter(|(id, _)| exists(ranks, **id)).map(|e| *e.1));
    let counters = entries.counters.iter();
    universe.extend(
        counters
            .filter(|((holder, _), _)| holder_exists(ranks, *holder))
            .map(|e| *e.1),
    );
    let stickers = entries.stickers.iter();
    universe.extend(
        stickers
            .filter(|((id, _), _)| exists(ranks, *id))
            .map(|e| *e.1),
    );
    for (_, effect) in game.effects().iter() {
        universe.insert(effect.timestamp);
        if let EffectOrigin::Static {
            granted_at: Some(g),
        } = effect.origin
        {
            universe.insert(g);
        }
    }
    dense_ranks(universe)
}

/// The effect-id ranks of `game`: registered effects and generator links.
fn effect_ranks(game: &GameState) -> BTreeMap<EffectId, u64> {
    let mut universe: BTreeSet<EffectId> = game.effects().iter().map(|(id, _)| id).collect();
    universe.extend(game.effect_generators().keys().copied());
    universe.extend(effect_links(game.effects()).values().copied());
    dense_ranks(universe)
}

/// The `/game/timestamp_order` payload (module documentation).
fn timestamp_order_payload(
    game: &GameState,
    ts: &BTreeMap<Timestamp, u64>,
    ranks: &ObjectRanks,
) -> Vec<u8> {
    let rank = |id: ObjectId| ranks.get(&id).copied().unwrap_or(id);
    let entries = game.timestamps().entries();
    let mut out = Vec::new();
    let objects: BTreeMap<_, _> = entries
        .objects
        .iter()
        .filter(|(id, _)| exists(ranks, **id))
        .map(|(&id, t)| (rank(id), t))
        .collect();
    let counters: BTreeMap<_, _> = entries
        .counters
        .iter()
        .filter(|((holder, _), _)| holder_exists(ranks, *holder))
        .map(|((holder, kind), t)| {
            let h = match *holder {
                CounterHolder::Object(id) => CounterHolder::Object(rank(id)),
                other => other,
            };
            ((h, kind), t)
        })
        .collect();
    let stickers: BTreeMap<_, _> = entries
        .stickers
        .iter()
        .filter(|((id, _), _)| exists(ranks, *id))
        .map(|(&(id, n), t)| ((rank(id), n), t))
        .collect();
    put_len(&mut out, objects.len() + counters.len() + stickers.len());
    for (id, t) in objects {
        put_variant(&mut out, 0);
        id.encode_canonical(&mut out);
        rank_of(ts, t).encode_canonical(&mut out);
    }
    for ((holder, kind), t) in counters {
        put_variant(&mut out, 1);
        holder.encode_canonical(&mut out);
        kind.encode_canonical(&mut out);
        rank_of(ts, t).encode_canonical(&mut out);
    }
    for ((host, sticker), t) in stickers {
        put_variant(&mut out, 2);
        host.encode_canonical(&mut out);
        sticker.encode_canonical(&mut out);
        rank_of(ts, t).encode_canonical(&mut out);
    }
    out
}

/// The `/game/effects` payload (module documentation).
fn effects_payload(
    game: &GameState,
    ts: &BTreeMap<Timestamp, u64>,
    ids: &BTreeMap<EffectId, u64>,
    ranks: &ObjectRanks,
) -> Vec<u8> {
    let rank = |id: ObjectId| ranks.get(&id).copied().unwrap_or(id);
    let effects = game.effects();
    let links = effect_links(effects);
    let mut out = Vec::new();
    put_len(&mut out, effects.len());
    for (id, effect) in effects.iter() {
        rank_of(ids, &id).encode_canonical(&mut out);
        effect.source.map(rank).encode_canonical(&mut out);
        effect.controller.encode_canonical(&mut out);
        rank_of(ts, &effect.timestamp).encode_canonical(&mut out);
        put_variant(&mut out, layer_tag(effect.layer));
        effect.is_cda.encode_canonical(&mut out);
        match effect.origin {
            EffectOrigin::Static { granted_at } => {
                put_variant(&mut out, 0);
                granted_at
                    .map(|g| rank_of(ts, &g))
                    .encode_canonical(&mut out);
            }
            EffectOrigin::Resolved => put_variant(&mut out, 1),
        }
        match &effect.affected {
            Affected::Objects(set) => Affected::Objects(set.iter().copied().map(rank).collect())
                .encode_canonical(&mut out),
            other => other.encode_canonical(&mut out),
        }
        effect.modification.encode_canonical(&mut out);
        links
            .get(&id)
            .map(|anchor| rank_of(ids, anchor))
            .encode_canonical(&mut out);
    }
    out
}

/// The `/game/generators` payload (module documentation).
fn generators_payload(
    game: &GameState,
    ids: &BTreeMap<EffectId, u64>,
    ranks: &ObjectRanks,
) -> Vec<u8> {
    let generators = game.effect_generators();
    let mut out = Vec::new();
    put_len(&mut out, generators.len());
    for (id, generator) in generators {
        rank_of(ids, id).encode_canonical(&mut out);
        ranks
            .get(&generator.source)
            .unwrap_or(&generator.source)
            .encode_canonical(&mut out);
        crate::layers::put_typed(&mut out, &generator.ability);
    }
    out
}

/// Every leaf of the rules-relevant tree of `(game, components)` (module documentation).
///
/// # Errors
/// [`LoopError::InvalidComponentName`] for the first (ascending) invalid component name.
pub(super) fn leaves(game: &GameState, components: &LoopComponents) -> Result<Leaves, LoopError> {
    ranked_leaves(game, components, &ObjectRanks::new())
}

pub(super) fn ranked_leaves(
    game: &GameState,
    components: &LoopComponents,
    ranks: &ObjectRanks,
) -> Result<Leaves, LoopError> {
    for name in components.keys() {
        check_name(name)?;
    }
    let mut out = Leaves::new();
    out.insert(named(&["game", "prng"]), encode_to_vec(game.prng()));
    let turn = game.turn();
    out.insert(
        named(&["game", "turn", "number"]),
        encode_to_vec(&turn.turn_number()),
    );
    out.insert(
        named(&["game", "turn", "active_player"]),
        encode_to_vec(&turn.active_player()),
    );
    out.insert(
        named(&["game", "turn", "priority_player"]),
        encode_to_vec(&turn.priority_player()),
    );
    out.insert(
        named(&["game", "turn", "order"]),
        encode_to_vec(game.turn_order()),
    );
    for player in game.players() {
        let base = named(&["game", "players"]).child(Label::index(player.id().get()));
        out.insert(
            base.child(Label::name("life")),
            encode_to_vec(&player.life()),
        );
        out.insert(
            base.child(Label::name("counters")),
            encode_to_vec(player.counters()),
        );
        out.insert(
            base.child(Label::name("designations")),
            encode_to_vec(player.designations()),
        );
    }
    let ts = timestamp_ranks(game, ranks);
    let ids = effect_ranks(game);
    out.insert(
        named(&["game", "timestamp_order"]),
        timestamp_order_payload(game, &ts, ranks),
    );
    out.insert(
        named(&["game", "effects"]),
        effects_payload(game, &ts, &ids, ranks),
    );
    out.insert(
        named(&["game", "generators"]),
        generators_payload(game, &ids, ranks),
    );
    for (name, payload) in components {
        out.insert(named(&["host", name]), payload.clone());
    }
    Ok(out)
}

/// Stores `payload` at `path`. Every path of the layout is at most four labels deep and no
/// leaf is a prefix of another, so `set_leaf` cannot fail here.
pub(super) fn put(tree: &mut MerkleTree, path: &ComponentPath, payload: Vec<u8>) {
    let stored = tree.set_leaf(path, payload);
    debug_assert!(stored.is_ok(), "loop layout rejected at {path}");
}

/// The rules-relevant Merkle tree of `(game, components)`, built from scratch (REQ-NFR-006):
/// use it with `fineprint_base::hash::diff_first_divergence` to locate the first differing
/// component of two states.
///
/// # Errors
/// [`LoopError::InvalidComponentName`] if a component name is empty or contains `/`.
pub fn rules_relevant_tree(
    game: &GameState,
    components: &LoopComponents,
) -> Result<MerkleTree, LoopError> {
    let mut tree = MerkleTree::new();
    for (path, payload) in leaves(game, components)? {
        put(&mut tree, &path, payload);
    }
    Ok(tree)
}

/// The rules-relevant hash of `(game, components)` as a pure full recompute: the root digest
/// of [`rules_relevant_tree`] (REQ-LOOP-001 item 1, REQ-NFR-006). The reference the
/// incremental [`LoopDetector::hash_of`](super::LoopDetector::hash_of) always equals.
///
/// # Errors
/// [`LoopError::InvalidComponentName`] if a component name is empty or contains `/`.
pub fn rules_relevant_hash(
    game: &GameState,
    components: &LoopComponents,
) -> Result<Digest, LoopError> {
    Ok(rules_relevant_tree(game, components)?.full_root_digest())
}
