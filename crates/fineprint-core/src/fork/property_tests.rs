// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Property tests of determinized forking over deterministic random worlds (REQ-API-004,
//! REQ-CORE-004): everything the viewer knows is identical in the fork (S4), no hidden identity
//! or hidden order influences the fork (S7), and equal inputs fork equally (S9). Hand-rolled
//! loops over a SplitMix64 stream; no sleeps, no clock (R7).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_base::prng::SplitMix64;

use super::tests::{Blank, World, catalog, def, det, library, view_without_hash};
use super::*;
use crate::memory::{CharacteristicsProvider, LkiStore, capture_lki_on_move};
use crate::objects::Characteristics;
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind};

/// Random worlds per property.
const WORLDS: u64 = 256;

const NAMES: [&str; 6] = ["a", "b", "c", "d", "e", "f"];

fn below(rng: &mut SplitMix64, n: u64) -> u64 {
    rng.next_u64() % n.max(1)
}

fn chance(rng: &mut SplitMix64, one_in: u64) -> bool {
    below(rng, one_in) == 0
}

fn small(n: u64) -> usize {
    usize::try_from(n).expect("small")
}

fn name(rng: &mut SplitMix64) -> &'static str {
    NAMES[small(below(rng, NAMES.len() as u64))]
}

/// A provider whose evaluated name is the object's TRUE `cardDefId`, so an LKI record carries
/// the identity of the card it describes.
struct TrueNames<'a>(&'a ForkComponents);

impl CharacteristicsProvider for TrueNames<'_> {
    fn characteristics(&self, id: ObjectId) -> Option<Characteristics> {
        let card = self.0.zones.object(id)?.card;
        let mut c = Blank.characteristics(id)?;
        c.names = BTreeSet::from([self.0.defs.get(&card)?.card_def_id.clone()]);
        Some(c)
    }
}

/// `c.lki` rebuilt from scratch: a record for each of `ids`, captured through [`TrueNames`]
/// as a zone change would (the object stays put, which is irrelevant to the store).
fn capture_lki(c: &mut ForkComponents, ids: &[ObjectId]) {
    let mut lki = LkiStore::new();
    for &id in ids {
        let destination = if c.zones.object(id).unwrap().zone.kind() == ZoneKind::Graveyard {
            ZoneKind::Exile
        } else {
            ZoneKind::Graveyard
        };
        assert!(
            capture_lki_on_move(
                &c.zones,
                &c.permanents,
                &c.memories,
                &TrueNames(c),
                &mut lki,
                id,
                &MoveRequest::new(destination),
            )
            .expect("captured")
        );
    }
    c.lki = lki;
}

/// A random world, its fork context and the viewer.
fn random_world(seed: u64) -> (World, ForkContext, PlayerId) {
    let mut rng = SplitMix64::new(seed);
    let player_count = 2 + small(below(&mut rng, 2));
    let mut w = World::new(rng.next_u64(), player_count);
    let players = w.c.zones.players();
    let mut true_counts: BTreeMap<PlayerId, BTreeMap<String, u32>> = BTreeMap::new();
    let mut objects = Vec::new();
    for &p in &players {
        let zones = [
            (ZoneKind::Library, 8, 0),
            (ZoneKind::Hand, 4, 0),
            (ZoneKind::Graveyard, 2, 0),
            (ZoneKind::Battlefield, 3, 3),
            (ZoneKind::Exile, 2, 2),
        ];
        for (kind, max, face_down_one_in) in zones {
            for _ in 0..below(&mut rng, max + 1) {
                let n = name(&mut rng);
                let face_down = face_down_one_in > 0 && chance(&mut rng, face_down_one_in);
                let id = w.add(n, p, kind, face_down);
                *true_counts
                    .entry(p)
                    .or_default()
                    .entry(format!("test.fork_{n}"))
                    .or_default() += 1;
                objects.push(id);
            }
        }
    }
    // Identity knowledge.
    for &id in &objects {
        for &v in &players {
            if chance(&mut rng, 5) {
                w.c.knowledge.add_known(&w.c.zones, id, v).expect("known");
            }
        }
        if chance(&mut rng, 12) {
            w.c.knowledge.reveal_to_all(&w.c.zones, id).expect("reveal");
        }
    }
    // Position knowledge.
    for &owner in &players {
        let lib = library(&w.c, owner);
        for &v in &players {
            for (i, &id) in lib.iter().enumerate() {
                if chance(&mut rng, 4) {
                    w.c.knowledge
                        .set_position_known(&w.c.zones, v, owner, i, id)
                        .expect("position");
                }
            }
        }
    }
    // Lists: exact lists hold every true card plus a few extras; the prior is generous. A
    // list or prior is occasionally missing, so errors are compared too.
    let mut deck_lists = BTreeMap::new();
    let mut prior = BTreeMap::new();
    for &p in &players {
        let mut l = true_counts.get(&p).cloned().unwrap_or_default();
        for n in NAMES {
            *l.entry(format!("test.fork_{n}")).or_default() +=
                u32::try_from(below(&mut rng, 2)).expect("small");
        }
        if !chance(&mut rng, 25) {
            deck_lists.insert(p, l);
        }
        if !chance(&mut rng, 25) {
            let entries: BTreeMap<String, u32> = NAMES
                .iter()
                .map(|n| {
                    let copies = 3 + u32::try_from(below(&mut rng, 8)).expect("small");
                    (format!("test.fork_{n}"), copies)
                })
                .collect();
            prior.insert(p, entries);
        }
    }
    let ctx = ForkContext {
        deck_lists_open: chance(&mut rng, 2),
        deck_lists,
        prior: UnknownCardPrior { lists: prior },
        catalog: catalog(&NAMES),
    };
    let viewer = players[small(below(&mut rng, players.len() as u64))];
    // Last known information for about a third of the objects, carrying their true identity.
    // A separate stream, so the rest of the world is as before.
    let mut lki_rng = SplitMix64::new(seed ^ 0x1c1);
    let lki_ids: Vec<ObjectId> =
        w.c.zones
            .all_object_ids()
            .into_iter()
            .filter(|_| chance(&mut lki_rng, 3))
            .collect();
    capture_lki(&mut w.c, &lki_ids);
    (w, ctx, viewer)
}

/// The objects `viewer` cannot identify in `c`, ascending.
fn unknown_slots(c: &ForkComponents, viewer: PlayerId) -> Vec<ObjectId> {
    c.zones
        .all_object_ids()
        .into_iter()
        .filter(|&id| !c.knowledge.can_identify(&c.zones, viewer, id).expect("ok"))
        .collect()
}

/// REQ-API-004, REQ-CORE-004 (S4): over 256 random worlds, everything the viewer knows is
/// identical in the fork: every object record, every identified definition, the viewer's
/// KnownTo memberships and library positions, `Knowledge::project`, `project_view` (except
/// the state hash), and the permanents, Memory, events and id generator; the LKI records of
/// identified cards are kept exactly and those of unknown-slot cards are dropped (S8); only
/// unknown slots get new definitions, all from the catalog.
#[test]
fn everything_the_player_knows_is_identical_in_the_fork() {
    let mut forked = 0;
    let mut dropped = 0;
    for seed in 0..WORLDS {
        let (w, ctx, p) = random_world(seed);
        let x = &w.c;
        let Ok(f) = fork_components(x, &det(p, seed), &ctx) else {
            continue;
        };
        forked += 1;
        let ids = x.zones.all_object_ids();
        assert_eq!(f.zones.all_object_ids(), ids, "seed {seed}");
        let unknown: BTreeSet<ObjectId> = unknown_slots(x, p).into_iter().collect();
        for &id in &ids {
            assert_eq!(f.zones.object(id), x.zones.object(id), "seed {seed}");
            assert_eq!(
                f.knowledge.can_identify(&f.zones, p, id),
                x.knowledge.can_identify(&x.zones, p, id),
                "seed {seed}"
            );
            assert_eq!(
                f.knowledge.known_to(&f.zones, id).expect("ok").contains(&p),
                x.knowledge.known_to(&x.zones, id).expect("ok").contains(&p),
                "seed {seed}"
            );
            let card = x.zones.object(id).expect("o").card;
            if unknown.contains(&id) {
                let d = f.defs.get(&card).expect("sampled");
                assert!(ctx.catalog.contains_key(&d.card_def_id), "seed {seed}");
            } else {
                assert_eq!(f.defs.get(&card), x.defs.get(&card), "seed {seed}");
            }
        }
        for owner in x.zones.players() {
            assert_eq!(
                f.knowledge.position_known(&f.zones, p, owner),
                x.knowledge.position_known(&x.zones, p, owner),
                "seed {seed}"
            );
            let set = |c: &ForkComponents| library(c, owner).into_iter().collect::<BTreeSet<_>>();
            assert_eq!(set(&f), set(x), "seed {seed}");
            for zone in [ZoneId::Hand(owner), ZoneId::Graveyard(owner)] {
                assert_eq!(
                    f.zones.contents(zone),
                    x.zones.contents(zone),
                    "seed {seed}"
                );
            }
        }
        for zone in [ZoneId::Battlefield, ZoneId::Exile, ZoneId::Stack] {
            assert_eq!(
                f.zones.contents(zone),
                x.zones.contents(zone),
                "seed {seed}"
            );
        }
        assert_eq!(
            f.knowledge.project(&f.zones, p).expect("v"),
            x.knowledge.project(&x.zones, p).expect("v"),
            "seed {seed}"
        );
        assert_eq!(
            view_without_hash(&f, p),
            view_without_hash(x, p),
            "seed {seed}"
        );
        assert_eq!(f.permanents, x.permanents);
        assert_eq!(f.memories, x.memories);
        let slot_cards: BTreeSet<_> = unknown
            .iter()
            .map(|&id| x.zones.object(id).expect("o").card)
            .collect();
        let mut kept = Vec::new();
        for id in x.lki.ids() {
            let record = x.lki.get(id).expect("record");
            if slot_cards.contains(&record.card()) {
                dropped += 1;
                assert!(
                    f.lki.get(id).is_none(),
                    "seed {seed}: LKI of a resampled card"
                );
            } else {
                kept.push(id);
                assert_eq!(
                    f.lki.get(id),
                    Some(record),
                    "seed {seed}: LKI of a known card"
                );
            }
        }
        assert_eq!(f.lki.ids(), kept, "seed {seed}: no other LKI record");
        assert_eq!(f.events, x.events);
        assert_eq!(f.ids, x.ids);
        let mut game = f.game.clone();
        *game.prng_mut() = x.game.prng().clone();
        assert_eq!(game, x.game, "only the PRNG of the game state changes");
    }
    assert!(forked >= 150, "most worlds fork: {forked}");
    assert!(dropped >= 100, "LKI records are dropped: {dropped}");
}

/// Y: `x` with every unknown slot of `viewer` given a random definition (and its LKI record,
/// if any, recaptured with that identity) and the free library objects (for `viewer`) put in
/// a random order. Knowledge is untouched.
fn hidden_variant(x: &ForkComponents, viewer: PlayerId, rng: &mut SplitMix64) -> ForkComponents {
    let mut y = x.clone();
    for id in unknown_slots(x, viewer) {
        let card = x.zones.object(id).expect("o").card;
        y.defs.insert(card, def(name(rng)));
    }
    capture_lki(&mut y, &x.lki.ids());
    for owner in x.zones.players() {
        let lib = library(x, owner);
        let known = x.knowledge.position_known(&x.zones, viewer, owner);
        let mut free: Vec<ObjectId> = lib
            .iter()
            .enumerate()
            .filter(|(i, _)| !known.contains_key(i))
            .map(|(_, &id)| id)
            .collect();
        for i in (1..free.len()).rev() {
            let j = small(below(rng, i as u64 + 1));
            free.swap(i, j);
        }
        let mut free = free.into_iter();
        let target: Vec<ObjectId> = (0..lib.len())
            .map(|i| {
                known
                    .get(&i)
                    .copied()
                    .or_else(|| free.next())
                    .expect("placed")
            })
            .collect();
        for id in target {
            let face_down = y.zones.object(id).expect("o").face_down;
            let req = MoveRequest {
                position: Position::Bottom,
                face_down,
                ..MoveRequest::new(ZoneKind::Library)
            };
            y.zones
                .move_object(&mut y.ids, id, req)
                .expect("reposition");
        }
        assert_eq!(
            y.knowledge.position_known(&y.zones, viewer, owner),
            known,
            "the variant keeps the viewer's knowledge"
        );
    }
    y
}

/// REQ-API-004, REQ-CORE-004 (S7, S8, noninterference): over 256 random worlds, a parent whose
/// unknown-slot definitions (and so the LKI records of those cards) and free library order
/// differ forks to exactly the same components, `lki` included (or the same error).
#[test]
fn no_hidden_identity_or_order_influences_the_fork() {
    let mut forked = 0;
    let mut lki_differs = 0;
    let mut differing_parents = 0;
    for seed in 0..WORLDS {
        let (w, ctx, p) = random_world(seed);
        let mut rng = SplitMix64::new(seed ^ 0x5eed);
        let request = det(p, seed.wrapping_mul(31));
        let fx = fork_components(&w.c, &request, &ctx);
        for _ in 0..2 {
            let y = hidden_variant(&w.c, p, &mut rng);
            if y != w.c {
                differing_parents += 1;
            }
            if y.lki != w.c.lki {
                lki_differs += 1;
            }
            let fy = fork_components(&y, &request, &ctx);
            assert_eq!(fx, fy, "seed {seed}");
        }
        if fx.is_ok() {
            forked += 1;
        }
    }
    assert!(forked >= 150, "most worlds fork: {forked}");
    assert!(
        lki_differs >= 50,
        "variants differ in hidden LKI: {lki_differs}"
    );
    assert!(
        differing_parents >= 300,
        "variants differ: {differing_parents}"
    );
}

/// REQ-API-004 (S9): over 256 random worlds the fork is a function of its inputs (repeated
/// forks are equal) and the parent is never changed.
#[test]
fn repeated_forks_are_equal() {
    for seed in 0..WORLDS {
        let (w, ctx, p) = random_world(seed);
        let before = w.c.clone();
        let a = fork_components(&w.c, &det(p, 7), &ctx);
        let b = fork_components(&w.c, &det(p, 7), &ctx);
        assert_eq!(a, b, "seed {seed}");
        assert_eq!(w.c, before, "seed {seed}");
    }
}
