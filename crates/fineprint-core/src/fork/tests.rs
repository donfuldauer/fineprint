// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of determinized forking (REQ-API-004). Synthetic cards only (R5): one vanilla
//! fixture definition renamed `test.fork_*`.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
use fineprint_base::prng::Pcg64Dxsm;
use fineprint_dsl::card::{CardDefinitionDSL, ColorBitmask, TextTokenStream};

use super::sample::{accept, draw_candidate, rejection_sample};
use super::*;
use crate::events::{EventBatch, EventContext, EventState, GameEvent};
use crate::memory::{CharacteristicsProvider, LkiStore, MemoryTable, capture_lki_on_move};
use crate::objects::Characteristics;
use crate::permanent::Permanents;
use crate::view::{ViewSource, Viewer, project_view};
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind, Zones, ZonesConfig};

pub(super) const P1: PlayerId = PlayerId::new(1);
pub(super) const P2: PlayerId = PlayerId::new(2);

const VANILLA: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");

/// The synthetic definition `test.fork_<name>`.
pub(super) fn def(name: &str) -> CardDefinitionDSL {
    let mut d = CardDefinitionDSL::from_json(VANILLA).expect("fixture loads");
    d.card_def_id = format!("test.fork_{name}");
    d
}

/// The catalog of `names`.
pub(super) fn catalog(names: &[&str]) -> BTreeMap<String, CardDefinitionDSL> {
    names
        .iter()
        .map(|n| (format!("test.fork_{n}"), def(n)))
        .collect()
}

/// A list `test.fork_<name>` to copies.
pub(super) fn list(entries: &[(&str, u32)]) -> BTreeMap<String, u32> {
    entries
        .iter()
        .map(|(n, c)| (format!("test.fork_{n}"), *c))
        .collect()
}

/// A world builder over [`ForkComponents`].
pub(super) struct World {
    pub(super) c: ForkComponents,
}

impl World {
    pub(super) fn new(seed: u64, players: usize) -> World {
        let game = GameState::new(seed, players, 20).expect("game");
        let ids: Vec<PlayerId> = game.players().map(|p| p.id()).collect();
        World {
            c: ForkComponents {
                zones: Zones::new(&ids, ZonesConfig::default()),
                game,
                ids: IdGenerator::new(),
                permanents: Permanents::new(),
                memories: MemoryTable::new(),
                lki: LkiStore::new(),
                events: EventState::new(),
                knowledge: Knowledge::new(),
                defs: BTreeMap::new(),
            },
        }
    }

    /// Adds a card of definition `test.fork_<name>` owned by `owner` at the bottom of `kind`.
    pub(super) fn add(
        &mut self,
        name: &str,
        owner: PlayerId,
        kind: ZoneKind,
        face_down: bool,
    ) -> ObjectId {
        let card = self.c.game.issue_card_id().expect("card id");
        self.c.defs.insert(card, def(name));
        let req = MoveRequest {
            position: Position::Bottom,
            face_down,
            ..MoveRequest::new(kind)
        };
        let id = self
            .c
            .zones
            .create_object(&mut self.c.ids, card, owner, req)
            .expect("object");
        if kind == ZoneKind::Battlefield {
            self.c.permanents.enter(id, owner, 0).expect("enters");
            if face_down {
                self.c
                    .permanents
                    .set_face_down(id, true)
                    .expect("face down");
            }
        }
        id
    }

    pub(super) fn card(&self, id: ObjectId) -> CardId {
        self.c.zones.object(id).expect("object").card
    }
}

pub(super) fn library(c: &ForkComponents, p: PlayerId) -> Vec<ObjectId> {
    c.zones.contents(ZoneId::Library(p))
}

pub(super) fn def_id(c: &ForkComponents, id: ObjectId) -> String {
    let card = c.zones.object(id).expect("object").card;
    c.defs.get(&card).expect("def").card_def_id.clone()
}

pub(super) fn det(p: PlayerId, salt: u64) -> ForkRequest {
    ForkRequest {
        determinize_for: Some(p),
        fork_salt: salt,
    }
}

/// The view of `viewer` with the state hash blanked.
pub(super) fn view_without_hash(
    c: &ForkComponents,
    viewer: PlayerId,
) -> crate::view::RedactedGameStateView {
    let src = ViewSource::new(
        &c.game,
        &c.zones,
        &c.permanents,
        &c.memories,
        &c.knowledge,
        &c.defs,
    )
    .with_events(&c.events);
    let mut v = project_view(&src, Viewer::Player(viewer)).expect("view");
    v.state_hash = String::new();
    v
}

/// A two-player world: P1 hand {a}, P1 library [b, c, d] (P1 knows the top), P2 hand {e, e},
/// P2 library [a, b, c], a public P2 creature {d}. Lists are exact and open.
fn standard() -> (World, ForkContext) {
    let mut w = World::new(11, 2);
    w.add("a", P1, ZoneKind::Hand, false);
    let top = w.add("b", P1, ZoneKind::Library, false);
    w.add("c", P1, ZoneKind::Library, false);
    w.add("d", P1, ZoneKind::Library, false);
    w.add("e", P2, ZoneKind::Hand, false);
    w.add("e", P2, ZoneKind::Hand, false);
    w.add("a", P2, ZoneKind::Library, false);
    w.add("b", P2, ZoneKind::Library, false);
    w.add("c", P2, ZoneKind::Library, false);
    w.add("d", P2, ZoneKind::Battlefield, false);
    w.c.knowledge
        .set_position_known(&w.c.zones, P1, P1, 0, top)
        .expect("known");
    let ctx = ForkContext {
        deck_lists_open: true,
        deck_lists: BTreeMap::from([
            (P1, list(&[("a", 1), ("b", 1), ("c", 1), ("d", 1)])),
            (
                P2,
                list(&[("a", 1), ("b", 1), ("c", 1), ("d", 1), ("e", 2)]),
            ),
        ]),
        prior: UnknownCardPrior::default(),
        catalog: catalog(&["a", "b", "c", "d", "e"]),
    };
    (w, ctx)
}

/// REQ-API-004 S1: a plain fork is exactly a deep copy; the PRNG is not reseeded and the
/// context and salt are ignored; mutating the fork never changes the parent.
#[test]
fn plain_fork_is_an_exact_copy() {
    let (w, _) = standard();
    let request = ForkRequest {
        determinize_for: None,
        fork_salt: 99,
    };
    let mut fork = fork_components(&w.c, &request, &ForkContext::default()).expect("fork");
    assert_eq!(fork, w.c);
    assert_eq!(fork.game.prng(), w.c.game.prng());
    let id = library(&fork, P1)[1];
    fork.zones
        .move_object(&mut fork.ids, id, MoveRequest::new(ZoneKind::Graveyard))
        .expect("move");
    fork.game.prng_mut().next_u64();
    assert_ne!(fork, w.c);
    assert_eq!(library(&w.c, P1).len(), 3);
    assert_eq!(*w.c.game.prng(), *standard().0.c.game.prng());
}

/// REQ-API-004 S9: the default request is a plain fork with salt 0.
#[test]
fn default_request_is_plain_with_salt_zero() {
    let r = ForkRequest::default();
    assert_eq!(r.determinize_for, None);
    assert_eq!(r.fork_salt, 0);
}

/// REQ-API-004 S2, REQ-CORE-001: the reseed is `Pcg64Dxsm::fork(salt)`, the bit-exact
/// SplitMix64 formula of FP-004; a world needing no draw ends with exactly that generator and
/// is otherwise an exact copy.
#[test]
fn reseed_value_when_nothing_is_hidden() {
    let mut w = World::new(5, 2);
    w.add("a", P1, ZoneKind::Hand, false);
    w.add("b", P2, ZoneKind::Battlefield, false);
    w.add("c", P2, ZoneKind::Graveyard, false);
    let salt = 0x0123_4567_89ab_cdef;
    let fork = fork_components(&w.c, &det(P1, salt), &ForkContext::default()).expect("fork");
    let (state, inc) = w.c.game.prng().raw();
    let lo = |x: u128| u64::try_from(x & u128::from(u64::MAX)).expect("fits");
    let hi = |x: u128| u64::try_from(x >> 64).expect("fits");
    let seed64 = hi(state) ^ lo(state) ^ hi(inc) ^ lo(inc) ^ salt;
    assert_eq!(*fork.game.prng(), Pcg64Dxsm::from_u64_seed(seed64));
    assert_eq!(*fork.game.prng(), w.c.game.prng().fork(salt));
    let mut expected = w.c.clone();
    *expected.game.prng_mut() = w.c.game.prng().fork(salt);
    assert_eq!(fork, expected);
}

/// REQ-API-004 S2: a fully forced resampling (one distinct candidate) and single free library
/// objects consume no draw.
#[test]
fn forced_resampling_draws_nothing() {
    let mut w = World::new(5, 2);
    let h = w.add("a", P2, ZoneKind::Hand, false);
    w.add("a", P2, ZoneKind::Library, false);
    let ctx = ForkContext {
        deck_lists_open: false,
        deck_lists: BTreeMap::new(),
        prior: UnknownCardPrior {
            lists: BTreeMap::from([(P2, list(&[("b", 5)]))]),
        },
        catalog: catalog(&["b"]),
    };
    let fork = fork_components(&w.c, &det(P1, 3), &ctx).expect("fork");
    assert_eq!(*fork.game.prng(), w.c.game.prng().fork(3));
    assert_eq!(def_id(&fork, h), "test.fork_b");
}

/// REQ-API-004 S2: `UnknownPlayer` for a determinize_for that is not a player.
#[test]
fn unknown_player() {
    let (w, ctx) = standard();
    let p9 = PlayerId::new(9);
    assert_eq!(
        fork_components(&w.c, &det(p9, 0), &ctx),
        Err(ForkError::UnknownPlayer(p9))
    );
}

/// REQ-API-004 S5: an exact list is required for the viewer's own unknown library cards and
/// for opponents when lists are open.
#[test]
fn missing_deck_list() {
    let (w, mut ctx) = standard();
    ctx.deck_lists.remove(&P1);
    assert_eq!(
        fork_components(&w.c, &det(P1, 0), &ctx),
        Err(ForkError::MissingDeckList(P1))
    );
    let (w, mut ctx) = standard();
    ctx.deck_lists.remove(&P2);
    assert_eq!(
        fork_components(&w.c, &det(P1, 0), &ctx),
        Err(ForkError::MissingDeckList(P2))
    );
}

/// REQ-API-004 S5: closed lists need a prior for an opponent with unknown slots, and the
/// opponent's true list is then never consulted.
#[test]
fn missing_prior_when_lists_are_closed() {
    let (w, mut ctx) = standard();
    ctx.deck_lists_open = false;
    assert_eq!(
        fork_components(&w.c, &det(P1, 0), &ctx),
        Err(ForkError::MissingPrior(P2))
    );
    ctx.prior.lists.insert(P2, list(&[("a", 5)]));
    ctx.deck_lists.remove(&P2);
    let fork = fork_components(&w.c, &det(P1, 0), &ctx).expect("fork");
    for id in fork.zones.contents(ZoneId::Hand(P2)) {
        assert_eq!(def_id(&fork, id), "test.fork_a");
    }
}

/// REQ-API-004 S5: lists of owners without unknown slots are not consulted.
#[test]
fn list_consulted_only_for_owners_with_slots() {
    let mut w = World::new(5, 2);
    w.add("a", P1, ZoneKind::Hand, false);
    w.add("b", P2, ZoneKind::Hand, false);
    let ctx = ForkContext {
        deck_lists_open: false,
        deck_lists: BTreeMap::new(),
        prior: UnknownCardPrior {
            lists: BTreeMap::from([(P2, list(&[("c", 1)]))]),
        },
        catalog: catalog(&["c"]),
    };
    // P1 has no unknown slots: no P1 list needed.
    assert!(fork_components(&w.c, &det(P1, 0), &ctx).is_ok());
}

/// REQ-API-004 S5: every cardDefId of a consulted list must be in the catalog.
#[test]
fn unknown_card_def() {
    let (w, mut ctx) = standard();
    ctx.catalog.remove("test.fork_e");
    assert_eq!(
        fork_components(&w.c, &det(P1, 0), &ctx),
        Err(ForkError::UnknownCardDef("test.fork_e".to_owned()))
    );
}

/// REQ-API-004 S5: an exact list with fewer copies than the viewer identifies is a mismatch.
#[test]
fn deck_list_mismatch() {
    let (w, mut ctx) = standard();
    // P2's public creature is `d`; the open list claims none.
    ctx.deck_lists
        .insert(P2, list(&[("a", 1), ("b", 1), ("c", 1), ("e", 2)]));
    assert_eq!(
        fork_components(&w.c, &det(P1, 0), &ctx),
        Err(ForkError::DeckListMismatch(P2))
    );
}

/// REQ-API-004 S5: a prior is clamped at zero where identified cards exceed it.
#[test]
fn prior_is_clamped_by_identified_cards() {
    let (w, mut ctx) = standard();
    ctx.deck_lists_open = false;
    // P2's public `d` exceeds the prior's 0 copies of `d`: clamped, no error.
    ctx.prior.lists.insert(P2, list(&[("a", 10), ("d", 0)]));
    let fork = fork_components(&w.c, &det(P1, 0), &ctx).expect("fork");
    for id in fork.zones.contents(ZoneId::Hand(P2)) {
        assert_eq!(def_id(&fork, id), "test.fork_a");
    }
}

/// REQ-API-004 S5: fewer candidates than unknown slots is `PoolTooSmall`.
#[test]
fn pool_too_small() {
    let (w, mut ctx) = standard();
    ctx.deck_lists.insert(
        P2,
        list(&[("a", 1), ("b", 1), ("c", 1), ("d", 1), ("e", 1)]),
    );
    assert_eq!(
        fork_components(&w.c, &det(P1, 0), &ctx),
        Err(ForkError::PoolTooSmall {
            owner: P2,
            needed: 5,
            available: 4
        })
    );
}

/// REQ-API-004 S5: the rejection sampler gives up after exactly its budget of candidates.
#[test]
fn unsatisfiable_after_budget() {
    let mut prng = Pcg64Dxsm::from_u64_seed(1);
    let pool = BTreeMap::from([("x".to_owned(), 2u64), ("y".to_owned(), 2)]);
    assert_eq!(
        rejection_sample(&mut prng, &pool, 2, FORK_SAMPLE_ATTEMPTS, |_| false),
        Err(ForkError::Unsatisfiable)
    );
    let mut reference = Pcg64Dxsm::from_u64_seed(1);
    for _ in 0..FORK_SAMPLE_ATTEMPTS {
        draw_candidate(&mut reference, &pool, 2);
    }
    assert_eq!(
        prng, reference,
        "exactly the budget of candidates was drawn"
    );
    // An accepting predicate takes the first candidate.
    let mut prng = Pcg64Dxsm::from_u64_seed(1);
    let mut reference = Pcg64Dxsm::from_u64_seed(1);
    let got = rejection_sample(&mut prng, &pool, 2, FORK_SAMPLE_ATTEMPTS, |_| true);
    assert_eq!(got, Ok(draw_candidate(&mut reference, &pool, 2)));
    // An empty pool yields a short candidate, which the predicate rejects.
    let mut prng = Pcg64Dxsm::from_u64_seed(1);
    assert!(draw_candidate(&mut prng, &BTreeMap::new(), 2).is_empty());
}

/// REQ-API-004 S5: the rejection predicate rejects a wrong length, an uncatalogued id and an
/// over-used id; it accepts a valid candidate.
#[test]
fn rejection_predicate() {
    let ctx = ForkContext {
        catalog: catalog(&["a", "b"]),
        ..ForkContext::default()
    };
    let pool = BTreeMap::from([
        ("test.fork_a".to_owned(), 1u64),
        ("test.fork_b".to_owned(), 1),
    ]);
    let a = "test.fork_a".to_owned();
    let b = "test.fork_b".to_owned();
    assert!(accept(&[a.clone(), b.clone()], &pool, 2, &ctx));
    assert!(!accept(std::slice::from_ref(&a), &pool, 2, &ctx));
    assert!(!accept(&[a.clone(), a.clone()], &pool, 2, &ctx));
    assert!(!accept(&["test.fork_z".to_owned(), b], &pool, 2, &ctx));
    let pool_z = BTreeMap::from([("test.fork_z".to_owned(), 1u64)]);
    assert!(!accept(&[a], &pool_z, 1, &ctx));
}

/// Blank characteristics for any object.
pub(super) struct Blank;

impl CharacteristicsProvider for Blank {
    fn characteristics(&self, _id: ObjectId) -> Option<Characteristics> {
        Some(Characteristics {
            names: BTreeSet::new(),
            mana_cost: None,
            color_indicator: None,
            colors: ColorBitmask::NONE,
            supertypes: BTreeSet::new(),
            card_types: BTreeSet::new(),
            subtypes: BTreeSet::new(),
            rules_text: TextTokenStream::default(),
            abilities: Vec::new(),
            power: None,
            toughness: None,
            loyalty: None,
            defense: None,
            hand_modifier: None,
            life_modifier: None,
        })
    }
}

/// Creates a token owned by `owner` through the event executor (it is marked as a token).
fn create_token(w: &mut World, owner: PlayerId) -> ObjectId {
    let card = w.c.game.issue_card_id().expect("card");
    let before = w.c.zones.all_object_ids();
    let c = &mut w.c;
    let mut ctx = EventContext {
        game: &mut c.game,
        zones: &mut c.zones,
        ids: &mut c.ids,
        permanents: &mut c.permanents,
        memories: &mut c.memories,
        lki: &mut c.lki,
        events: &mut c.events,
        provider: &Blank,
    };
    ctx.execute_batch(&EventBatch::from_events(vec![GameEvent::CreateToken {
        owner,
        card,
        controller: None,
    }]))
    .expect("token");
    w.c.defs.insert(card, def("token"));
    let id =
        w.c.zones
            .all_object_ids()
            .into_iter()
            .find(|id| !before.contains(id))
            .expect("new object");
    assert!(w.c.events.markers().is_token(card));
    id
}

/// REQ-API-004 S3, S5: an identified token is kept as it is and is not subtracted from the
/// owner's list; an unidentified (face-down) token cannot be resampled and fails closed.
#[test]
fn tokens() {
    let mut w = World::new(5, 2);
    let tok = create_token(&mut w, P2);
    w.add("a", P2, ZoneKind::Hand, false);
    let ctx = ForkContext {
        deck_lists_open: true,
        deck_lists: BTreeMap::from([(P2, list(&[("a", 1)]))]),
        catalog: catalog(&["a"]),
        ..ForkContext::default()
    };
    // The public token is not in the exact list, yet no mismatch.
    let fork = fork_components(&w.c, &det(P1, 0), &ctx).expect("fork");
    assert_eq!(def_id(&fork, tok), "test.fork_token");
    // Turned face down (same-zone move keeps the id), it is an unknown slot for P1.
    let req = MoveRequest {
        face_down: true,
        ..MoveRequest::new(ZoneKind::Battlefield)
    };
    let moved =
        w.c.zones
            .move_object(&mut w.c.ids, tok, req)
            .expect("face down");
    assert_eq!(moved.new, tok);
    // Battlefield visibility follows the live permanent's status.
    w.c.permanents.set_face_down(tok, true).expect("face down");
    assert!(w.c.permanents.get(tok).expect("token").status().face_down);
    assert!(matches!(
        fork_components(&w.c, &det(P1, 0), &ctx),
        Err(ForkError::Internal(_))
    ));
}

/// Captures the LKI of `id` and moves it to `to` (a zone change, as the event executor does).
fn capture_and_move(w: &mut World, id: ObjectId, to: ZoneKind) -> ObjectId {
    let req = MoveRequest::new(to);
    capture_lki_on_move(
        &w.c.zones,
        &w.c.permanents,
        &w.c.memories,
        &Blank,
        &mut w.c.lki,
        id,
        &req,
    )
    .expect("captured");
    w.c.zones
        .move_object(&mut w.c.ids, id, req)
        .expect("moved")
        .new
}

/// REQ-API-004 S5, S8: an LKI record describing a card that is now an unknown slot (a card
/// P2 drew, unknown to P1) is dropped from P1's fork instead of failing: the fork succeeds,
/// its store no longer holds the record, and the parent's store still does. For P2, who
/// identifies the card, the record is kept exactly.
#[test]
fn lki_of_a_resampled_card_is_dropped() {
    let mut w = World::new(5, 2);
    let lib = w.add("a", P2, ZoneKind::Library, false);
    capture_and_move(&mut w, lib, ZoneKind::Hand);
    let ctx = ForkContext {
        deck_lists_open: true,
        deck_lists: BTreeMap::from([(P2, list(&[("a", 1)]))]),
        prior: UnknownCardPrior::default(),
        catalog: catalog(&["a"]),
    };
    let parent = w.c.clone();
    assert_eq!(parent.lki.len(), 1);
    let fork = fork_components(&w.c, &det(P1, 0), &ctx).expect("a consistent context forks");
    assert!(fork.lki.get(lib).is_none(), "the record is dropped");
    assert_eq!(fork.lki.len(), 0);
    assert!(w.c.lki.get(lib).is_some(), "the parent keeps it");
    assert_eq!(w.c, parent, "the parent is unchanged");
    let fork = fork_components(&w.c, &det(P2, 0), &ctx).expect("fork");
    assert_eq!(fork.lki, w.c.lki);
}

/// REQ-API-004 S4, S8: when LKI records of identified and of unknown-slot cards coexist, only
/// those of unknown-slot cards are dropped; the others are kept byte-for-byte (equal records).
#[test]
fn lki_of_identified_cards_is_kept_beside_dropped_records() {
    let mut w = World::new(5, 2);
    // P2 draws (hidden from P1), a P2 permanent dies (public), P1 draws (P1 knows it), and a
    // P2 hand card is exiled face down (hidden from P1).
    let drawn = w.add("a", P2, ZoneKind::Library, false);
    capture_and_move(&mut w, drawn, ZoneKind::Hand);
    let died = w.add("b", P2, ZoneKind::Battlefield, false);
    capture_and_move(&mut w, died, ZoneKind::Graveyard);
    let own = w.add("a", P1, ZoneKind::Library, false);
    capture_and_move(&mut w, own, ZoneKind::Hand);
    let hand = w.add("b", P2, ZoneKind::Hand, false);
    let exile = MoveRequest {
        face_down: true,
        ..MoveRequest::new(ZoneKind::Exile)
    };
    capture_lki_on_move(
        &w.c.zones,
        &w.c.permanents,
        &w.c.memories,
        &Blank,
        &mut w.c.lki,
        hand,
        &exile,
    )
    .expect("captured");
    let exiled =
        w.c.zones
            .move_object(&mut w.c.ids, hand, exile)
            .expect("exiled")
            .new;
    // Its owner looked at it; P1 did not.
    w.c.knowledge
        .add_known(&w.c.zones, exiled, P2)
        .expect("known");
    let ctx = ForkContext {
        deck_lists_open: true,
        deck_lists: BTreeMap::from([(P1, list(&[("a", 1)])), (P2, list(&[("a", 1), ("b", 2)]))]),
        prior: UnknownCardPrior::default(),
        catalog: catalog(&["a", "b"]),
    };
    assert_eq!(w.c.lki.len(), 4);
    let parent = w.c.clone();
    for salt in 0..4 {
        let fork = fork_components(&w.c, &det(P1, salt), &ctx).expect("fork");
        assert_eq!(fork.lki.ids(), vec![died, own]);
        assert_eq!(fork.lki.get(died), w.c.lki.get(died));
        assert_eq!(fork.lki.get(own), w.c.lki.get(own));
        assert!(fork.lki.get(drawn).is_none());
        assert!(fork.lki.get(hand).is_none());
    }
    assert_eq!(w.c, parent, "the parent is unchanged");
    // P2 identifies every card but P1's drawn one.
    let fork = fork_components(&w.c, &det(P2, 0), &ctx).expect("fork");
    assert_eq!(fork.lki.ids(), vec![drawn, died, hand]);
    // The plain fork is an exact clone, LKI included.
    let plain = fork_components(&w.c, &ForkRequest::default(), &ctx).expect("fork");
    assert_eq!(plain, w.c);
}

/// REQ-API-004 S5, S7: closed lists sample only from the prior; a true hidden identity absent
/// from the prior never appears.
#[test]
fn closed_lists_sample_only_from_the_prior() {
    let mut w = World::new(5, 2);
    let hand: Vec<ObjectId> = (0..3)
        .map(|_| w.add("secret", P2, ZoneKind::Hand, false))
        .collect();
    let ctx = ForkContext {
        deck_lists_open: false,
        deck_lists: BTreeMap::from([(P2, list(&[("secret", 3)]))]),
        prior: UnknownCardPrior {
            lists: BTreeMap::from([(P2, list(&[("a", 2), ("b", 2)]))]),
        },
        catalog: catalog(&["a", "b", "secret"]),
    };
    for salt in 0..20 {
        let fork = fork_components(&w.c, &det(P1, salt), &ctx).expect("fork");
        for &id in &hand {
            let d = def_id(&fork, id);
            assert!(d == "test.fork_a" || d == "test.fork_b", "{d}");
        }
    }
}

/// REQ-API-004 S5: with |M_O| == k_O the sampled multiset is M_O itself, and identified cards
/// are subtracted from the open list.
#[test]
fn open_list_multiset_is_the_constrained_multiset() {
    let (w, ctx) = standard();
    for salt in 0..10 {
        let fork = fork_components(&w.c, &det(P1, salt), &ctx).expect("fork");
        let mut got: Vec<String> = fork
            .zones
            .contents(ZoneId::Hand(P2))
            .into_iter()
            .chain(library(&fork, P2))
            .map(|id| def_id(&fork, id))
            .collect();
        got.sort();
        let want = ["a", "b", "c", "e", "e"].map(|n| format!("test.fork_{n}"));
        assert_eq!(got, want);
    }
}

/// REQ-API-004 S4, S6: P's known library position and identified cards are preserved exactly;
/// the free objects move only among the free indices and keep their ids; other viewers'
/// position entries for the permuted library are cleared.
#[test]
fn positions_known_are_kept_and_free_ones_permuted() {
    let mut w = World::new(5, 2);
    let lib: Vec<ObjectId> = ["a", "b", "c", "d", "e", "a", "b"]
        .iter()
        .map(|n| w.add(n, P1, ZoneKind::Library, false))
        .collect();
    w.c.knowledge
        .set_position_known(&w.c.zones, P1, P1, 2, lib[2])
        .expect("known");
    // P1 knows lib[5] is somewhere in the library (set knowledge), not where.
    w.c.knowledge
        .add_known(&w.c.zones, lib[5], P1)
        .expect("known");
    // P2 knows the top of P1's library.
    w.c.knowledge
        .set_position_known(&w.c.zones, P2, P1, 0, lib[0])
        .expect("known");
    let ctx = ForkContext {
        deck_lists: BTreeMap::from([(
            P1,
            list(&[("a", 2), ("b", 2), ("c", 1), ("d", 1), ("e", 1)]),
        )]),
        catalog: catalog(&["a", "b", "c", "d", "e"]),
        ..ForkContext::default()
    };
    let mut orders = BTreeSet::new();
    for salt in 0..12 {
        let fork = fork_components(&w.c, &det(P1, salt), &ctx).expect("fork");
        let flib = library(&fork, P1);
        assert_eq!(flib[2], lib[2]);
        assert_eq!(
            flib.iter().copied().collect::<BTreeSet<_>>(),
            lib.iter().copied().collect::<BTreeSet<_>>()
        );
        assert_eq!(
            fork.knowledge.position_known(&fork.zones, P1, P1),
            w.c.knowledge.position_known(&w.c.zones, P1, P1)
        );
        assert!(
            fork.knowledge
                .position_known(&fork.zones, P2, P1)
                .is_empty()
        );
        assert_eq!(def_id(&fork, lib[2]), "test.fork_c");
        assert_eq!(def_id(&fork, lib[5]), "test.fork_a");
        assert_eq!(
            fork.zones.object(lib[5]).expect("o").zone,
            ZoneId::Library(P1)
        );
        assert!(
            fork.knowledge
                .can_identify(&fork.zones, P1, lib[5])
                .expect("ok")
        );
        assert_eq!(fork.ids, w.c.ids);
        orders.insert(flib);
    }
    assert!(orders.len() > 1, "free objects are re-randomised");
    // Forking for P2 instead: P2's entry for P1's top card is re-established unchanged.
    let open = ForkContext {
        deck_lists_open: true,
        ..ctx
    };
    let fork = fork_components(&w.c, &det(P2, 0), &open).expect("fork");
    assert_eq!(fork.zones.contents(ZoneId::Library(P1))[0], lib[0]);
    assert_eq!(
        fork.knowledge.position_known(&fork.zones, P2, P1),
        w.c.knowledge.position_known(&w.c.zones, P2, P1)
    );
}

/// REQ-API-004 S3, S4: an opponent's face-down permanent is resampled; the viewer's own
/// face-down permanent and a face-down exiled card it may look at are preserved.
#[test]
fn face_down_objects() {
    let mut w = World::new(5, 2);
    let theirs = w.add("secret", P2, ZoneKind::Battlefield, true);
    let mine = w.add("b", P1, ZoneKind::Battlefield, true);
    let exiled = w.add("c", P2, ZoneKind::Exile, true);
    w.c.knowledge
        .grant_look(&w.c.zones, exiled, P1)
        .expect("look");
    let ctx = ForkContext {
        deck_lists_open: true,
        deck_lists: BTreeMap::from([(P2, list(&[("a", 1), ("c", 1)]))]),
        catalog: catalog(&["a", "c"]),
        ..ForkContext::default()
    };
    let fork = fork_components(&w.c, &det(P1, 0), &ctx).expect("fork");
    assert_eq!(def_id(&fork, theirs), "test.fork_a");
    assert_eq!(def_id(&fork, mine), "test.fork_b");
    assert_eq!(def_id(&fork, exiled), "test.fork_c");
    assert_eq!(fork.zones.object(theirs), w.c.zones.object(theirs));
    assert_eq!(fork.permanents, w.c.permanents);
    assert_eq!(w.card(theirs), fork.zones.object(theirs).expect("o").card);
}

/// REQ-API-004 S4: the viewer's projections are identical in the fork (except the state hash).
#[test]
fn viewer_projection_is_identical() {
    let (w, ctx) = standard();
    let fork = fork_components(&w.c, &det(P1, 4), &ctx).expect("fork");
    assert_eq!(
        fork.knowledge.project(&fork.zones, P1).expect("v"),
        w.c.knowledge.project(&w.c.zones, P1).expect("v")
    );
    assert_eq!(view_without_hash(&fork, P1), view_without_hash(&w.c, P1));
}

/// REQ-API-004 S9: same parent, request and context give equal forks (10 runs); different
/// salts give different PRNGs and samples.
#[test]
fn same_salt_same_fork_and_salts_differ() {
    let (w, ctx) = standard();
    let first = fork_components(&w.c, &det(P1, 77), &ctx).expect("fork");
    for _ in 0..10 {
        assert_eq!(
            fork_components(&w.c, &det(P1, 77), &ctx).expect("fork"),
            first
        );
    }
    let mut samples = BTreeSet::new();
    let mut prngs = BTreeSet::new();
    for salt in 0..8u64 {
        let f = fork_components(&w.c, &det(P1, salt), &ctx).expect("fork");
        prngs.insert(f.game.prng().raw());
        let s: Vec<String> = f
            .zones
            .contents(ZoneId::Hand(P2))
            .into_iter()
            .chain(library(&f, P2))
            .map(|id| def_id(&f, id))
            .collect();
        samples.insert(s);
    }
    assert_eq!(prngs.len(), 8);
    assert!(samples.len() > 1);
}

/// REQ-API-004 S5, S6 golden value: the frozen draw scheme on the standard world, salt 8
/// (chosen so that both libraries and the identities change).
/// Changing the scheme changes this output; that is a recorded decision, not a test update.
#[test]
fn golden_sampling_scheme() {
    let (w, ctx) = standard();
    let fork = fork_components(&w.c, &det(P1, GOLDEN_SALT), &ctx).expect("fork");
    let p2: Vec<String> = fork
        .zones
        .contents(ZoneId::Hand(P2))
        .into_iter()
        .chain(library(&fork, P2))
        .map(|id| def_id(&fork, id))
        .collect();
    let p1_lib: Vec<u64> = library(&fork, P1).iter().map(|id| id.get()).collect();
    let p2_lib: Vec<u64> = library(&fork, P2).iter().map(|id| id.get()).collect();
    let (state, inc) = fork.game.prng().raw();
    let got = (p2, p1_lib, p2_lib, state, inc);
    assert_eq!(got, golden_expected(), "frozen fork sampling output");
}

const GOLDEN_SALT: u64 = 8;

/// The frozen golden output of [`golden_sampling_scheme`].
fn golden_expected() -> (Vec<String>, Vec<u64>, Vec<u64>, u128, u128) {
    (
        ["e", "a", "c", "e", "b"]
            .iter()
            .map(|n| format!("test.fork_{n}"))
            .collect(),
        vec![2, 4, 3],
        vec![9, 8, 7],
        273_729_972_746_146_728_356_730_072_435_365_910_344,
        257_471_546_480_250_200_175_923_903_065_480_213_485,
    )
}

/// REQ-API-004: errors display without hidden identities and implement `Error`.
#[test]
fn errors_display() {
    let all = [
        ForkError::UnknownPlayer(P1),
        ForkError::MissingDeckList(P1),
        ForkError::MissingPrior(P2),
        ForkError::UnknownCardDef("test.fork_a".to_owned()),
        ForkError::DeckListMismatch(P2),
        ForkError::PoolTooSmall {
            owner: P2,
            needed: 3,
            available: 1,
        },
        ForkError::Unsatisfiable,
        ForkError::Internal("x".to_owned()),
    ];
    let texts: BTreeSet<String> = all.iter().map(ToString::to_string).collect();
    assert_eq!(texts.len(), all.len());
    let e: &dyn std::error::Error = &all[0];
    assert!(e.source().is_none());
}

/// REQ-API-004, REQ-CORE-004: a teammate shares their hand only. Their private
/// knowledge of a library slot is shared only if the viewer also controls them.
#[test]
fn req_api_004_teammate_hand_and_controlled_positions() {
    let mut w = World::new(73, 4);
    crate::format::paired::install(&mut w.c.game);
    let other = PlayerId::new(3);
    let visible = w.add("visible", P2, ZoneKind::Hand, false);
    let hidden = w.add("hidden", other, ZoneKind::Hand, false);
    let top = w.add("top", P2, ZoneKind::Library, false);
    for _ in 0..3 {
        w.add("private", P2, ZoneKind::Library, false);
    }
    w.c.knowledge
        .set_position_known(&w.c.zones, P2, P2, 0, top)
        .unwrap();
    let mut ctx = ForkContext {
        catalog: catalog(&["sample"]),
        ..ForkContext::default()
    };
    ctx.prior.lists.insert(P2, list(&[("sample", 5)]));
    ctx.prior.lists.insert(other, list(&[("sample", 1)]));
    let mut control = crate::turn::PlayerControl::new();
    control.add_control_effect(P2, P1);
    control.begin_turn(P2);
    let before = w.c.clone();
    for salt in [0, 1, 2] {
        let request = det(P1, salt);
        let child = fork_components(&w.c, &request, &ctx).unwrap();
        assert_eq!(view_without_hash(&w.c, P1), view_without_hash(&child, P1));
        assert_eq!(def_id(&child, visible), "test.fork_visible");
        for id in [hidden, top] {
            assert_eq!(def_id(&child, id), "test.fork_sample");
        }
        let child = fork_with_control(&w.c, &request, &ctx, &control).unwrap();
        assert_eq!(library(&child, P2)[0], top);
        assert_eq!(def_id(&child, top), "test.fork_top");
        assert_eq!(def_id(&child, hidden), "test.fork_sample");
        assert_eq!(
            child.knowledge.position_known(&child.zones, P2, P2).get(&0),
            Some(&top)
        );
        assert!(
            child
                .knowledge
                .position_known(&child.zones, P1, P2)
                .is_empty()
        );
        assert_eq!(w.c, before);
    }
}

/// REQ-API-004, REQ-CORE-004. Implicit battlefield knowledge follows control.
#[test]
fn req_api_004_face_down_control_change() {
    let mut w = World::new(42, 2);
    let id = w.add("hidden", P1, ZoneKind::Battlefield, true);
    w.c.permanents.set_controller(id, P2, 0).unwrap();
    let ctx = ForkContext::default();
    let child = fork_components(&w.c, &det(P2, 0), &ctx).unwrap();
    assert_eq!(def_id(&child, id), "test.fork_hidden");
    assert!(matches!(
        fork_components(&w.c, &det(P1, 0), &ctx),
        Err(ForkError::MissingDeckList(_))
    ));
    w.c.knowledge.add_known(&w.c.zones, id, P1).unwrap();
    assert!(fork_components(&w.c, &det(P1, 0), &ctx).is_ok());
}
