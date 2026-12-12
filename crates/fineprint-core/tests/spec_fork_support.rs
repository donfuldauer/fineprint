// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the `fineprint_core::fork` spec tests (REQ-API-004; REQ-CORE-004,
//! REQ-CORE-001, REQ-CORE-006). Black-box: written from the FP-083 work-item brief only; the
//! implementation under `src/fork/` was never read.
//!
//! Each `spec_fork_*.rs` test file includes this file with `#[path]`; on its own it is an empty
//! test target. Every card is a synthetic definition with a neutral, fixed-width id
//! (`test.fork_aNN`, outside-the-catalog ones `test.fork_zNN`) and name (R5). All randomness
//! comes from `SplitMix64` seeded with literals (R3); nothing reads a clock (R7).
//!
//! Worlds are built from a RECIPE (a list of [`Op`]s applied through the public component APIs:
//! `Zones`, `Permanents`, `MemoryTable`, `capture_lki_on_move`, `Knowledge`, `EventState`). A
//! recipe can be replayed with a different target order for each library (same ObjectIds, same
//! CardIds), which builds the S7 (b) noninterference partner of a world.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
use fineprint_base::prng::SplitMix64;
use fineprint_core::events::EventState;
use fineprint_core::knowledge::Knowledge;
use fineprint_core::memory::{
    CharacteristicsProvider, ChoiceValue, LkiStore, MemoryTable, capture_lki_on_move,
};
use fineprint_core::objects::Characteristics;
use fineprint_core::permanent::Permanents;
use fineprint_core::state::GameState;
use fineprint_core::view::{RedactedGameStateView, ViewSource, Viewer, project_view};
use fineprint_core::zones::{MoveRequest, Position, ZoneId, ZoneKind, Zones, ZonesConfig};
use fineprint_dsl::card::{
    CardDefinitionDSL, ColorBitmask, SupportStatus, TextTokenStream, ValueExpressionAST,
};

pub use fineprint_core::fork::{
    ForkComponents, ForkContext, ForkError, ForkRequest, UnknownCardPrior, fork_components,
};

// ---------------------------------------------------------------------------------------------
// ids
// ---------------------------------------------------------------------------------------------

pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);
pub const P3: PlayerId = PlayerId::new(3);

pub fn pid(n: u64) -> PlayerId {
    PlayerId::new(n)
}

/// Salts used by the property tests (several, including 0 and the all-ones word).
pub const SALTS: [u64; 3] = [0, 0x5EED_0000_0000_0017, u64::MAX];

// ---------------------------------------------------------------------------------------------
// deterministic generator (R3: literal seeds only)
// ---------------------------------------------------------------------------------------------

pub struct Gen(SplitMix64);

impl Gen {
    pub fn new(seed: u64) -> Gen {
        Gen(SplitMix64::new(seed))
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0.next_u64()
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            usize::try_from(self.next_u64() % (n as u64)).expect("fits")
        }
    }
    pub fn range(&mut self, lo: usize, hi_incl: usize) -> usize {
        lo + self.below(hi_incl - lo + 1)
    }
    pub fn flip(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    pub fn chance(&mut self, num: u64, den: u64) -> bool {
        self.next_u64() % den < num
    }
    pub fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len())]
    }
    /// A Fisher-Yates shuffle driven by this test generator.
    pub fn shuffle<T>(&mut self, xs: &mut [T]) {
        for i in (1..xs.len()).rev() {
            let j = self.below(i + 1);
            xs.swap(i, j);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// synthetic definitions (R5)
// ---------------------------------------------------------------------------------------------

const TEMPLATE: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");

/// Number of distinct synthetic catalog definitions.
pub const N_DEFS: usize = 12;
/// Number of distinct synthetic definitions that are never in a catalog.
pub const N_ALIEN: usize = 6;

/// `test.fork_aNN` for `i` in `1..=N_DEFS` (fixed width).
pub fn def_id(i: usize) -> String {
    format!("test.fork_a{i:02}")
}

/// `test.fork_zNN`: definitions outside every catalog and every list.
pub fn alien_id(i: usize) -> String {
    format!("test.fork_z{i:02}")
}

/// A sealed synthetic vanilla creature definition with the given id and name.
pub fn make_def(id: &str, name: &str) -> CardDefinitionDSL {
    let mut d = CardDefinitionDSL::from_json(TEMPLATE.as_bytes()).expect("template loads");
    d.card_def_id = id.to_string();
    for f in &mut d.faces {
        f.name = name.to_string();
    }
    d.support_status = SupportStatus::AutoParsed;
    d.known_gaps = None;
    d.seal().expect("seal")
}

fn defs_cache() -> &'static (Vec<CardDefinitionDSL>, Vec<CardDefinitionDSL>) {
    static CACHE: OnceLock<(Vec<CardDefinitionDSL>, Vec<CardDefinitionDSL>)> = OnceLock::new();
    CACHE.get_or_init(|| {
        let cat = (1..=N_DEFS)
            .map(|i| make_def(&def_id(i), &format!("test.fork_name_b{i:02}")))
            .collect();
        let alien = (1..=N_ALIEN)
            .map(|i| make_def(&alien_id(i), &format!("test.fork_name_y{i:02}")))
            .collect();
        (cat, alien)
    })
}

/// Catalog definition `i` (1-based).
pub fn synth(i: usize) -> CardDefinitionDSL {
    defs_cache().0[i - 1].clone()
}

/// Outside-the-catalog definition `i` (1-based).
pub fn alien(i: usize) -> CardDefinitionDSL {
    defs_cache().1[i - 1].clone()
}

/// The full catalog by cardDefId.
pub fn catalog_map() -> BTreeMap<String, CardDefinitionDSL> {
    (1..=N_DEFS).map(|i| (def_id(i), synth(i))).collect()
}

/// A list from `(catalog index, copies)` pairs.
pub fn list(entries: &[(usize, u32)]) -> BTreeMap<String, u32> {
    let mut m = BTreeMap::new();
    for &(i, n) in entries {
        *m.entry(def_id(i)).or_insert(0) += n;
    }
    m
}

// ---------------------------------------------------------------------------------------------
// LKI provider: constant characteristics (independent of `defs`, so the S7 partners agree)
// ---------------------------------------------------------------------------------------------

pub struct ConstProvider(Characteristics);

impl ConstProvider {
    pub fn new() -> ConstProvider {
        let mut names = BTreeSet::new();
        names.insert("test.fork_lki_shape".to_string());
        let mut types = BTreeSet::new();
        types.insert("Creature".to_string());
        ConstProvider(Characteristics {
            names,
            mana_cost: None,
            color_indicator: None,
            colors: ColorBitmask::new(0).expect("valid mask"),
            supertypes: BTreeSet::new(),
            card_types: types,
            subtypes: BTreeSet::new(),
            rules_text: TextTokenStream::default(),
            abilities: Vec::new(),
            power: Some(ValueExpressionAST::Literal(2)),
            toughness: Some(ValueExpressionAST::Literal(2)),
            loyalty: None,
            defense: None,
            hand_modifier: None,
            life_modifier: None,
        })
    }
}

impl Default for ConstProvider {
    fn default() -> ConstProvider {
        ConstProvider::new()
    }
}

impl CharacteristicsProvider for ConstProvider {
    fn characteristics(&self, _id: ObjectId) -> Option<Characteristics> {
        Some(self.0.clone())
    }
}

// ---------------------------------------------------------------------------------------------
// recipes and the world builder
// ---------------------------------------------------------------------------------------------

/// Which definition a created card gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefRef {
    Catalog(usize),
    Alien(usize),
}

impl DefRef {
    pub fn def(self) -> CardDefinitionDSL {
        match self {
            DefRef::Catalog(i) => synth(i),
            DefRef::Alien(i) => alien(i),
        }
    }
}

/// One recipe step. Object references are ObjectIds recorded when the recipe was first built
/// (a replay issues the same ids in the same order).
#[derive(Clone, Debug)]
pub enum Op {
    Create {
        id: ObjectId,
        def: DefRef,
        owner: PlayerId,
        req: MoveRequest,
    },
    Tap(ObjectId),
    Remember(ObjectId),
    /// Capture LKI, move, keep Permanents and Memory up to date, then `Knowledge::on_move_observed`.
    Move {
        id: ObjectId,
        req: MoveRequest,
        observers: Vec<PlayerId>,
    },
    AddKnown(ObjectId, PlayerId),
    RevealAll(ObjectId),
    GrantLook(ObjectId, PlayerId),
    /// `set_position_known(viewer, owner, <current index of id>, id)`.
    SetPos {
        viewer: PlayerId,
        owner: PlayerId,
        id: ObjectId,
    },
    Shuffle(PlayerId),
    SpellCast(PlayerId),
}

/// A world under construction plus its recipe.
pub struct Builder {
    pub c: ForkComponents,
    pub recipe: Vec<Op>,
    pub seed: u64,
    pub n_players: usize,
    next_card: u64,
    /// Target final library order per owner (replays only).
    lib_target: BTreeMap<PlayerId, Vec<ObjectId>>,
    provider: ConstProvider,
}

/// Empty components with `n` players (ids 1..=n) and the PRNG seeded from `seed`.
pub fn empty_components(seed: u64, n: usize) -> ForkComponents {
    let game = GameState::new(seed, n, 20).expect("game state");
    let players = game.turn_order().to_vec();
    ForkComponents {
        game,
        zones: Zones::new(&players, ZonesConfig::default()),
        ids: IdGenerator::new(),
        permanents: Permanents::new(),
        memories: MemoryTable::new(),
        lki: LkiStore::new(),
        events: EventState::new(),
        knowledge: Knowledge::new(),
        defs: BTreeMap::new(),
    }
}

impl Builder {
    pub fn new(seed: u64, n_players: usize) -> Builder {
        Builder {
            c: empty_components(seed, n_players),
            recipe: Vec::new(),
            seed,
            n_players,
            next_card: 1,
            lib_target: BTreeMap::new(),
            provider: ConstProvider::new(),
        }
    }

    pub fn players(&self) -> Vec<PlayerId> {
        self.c.zones.players()
    }

    pub fn library(&self, owner: PlayerId) -> Vec<ObjectId> {
        self.c.zones.contents(ZoneId::Library(owner))
    }

    pub fn hand(&self, owner: PlayerId) -> Vec<ObjectId> {
        self.c.zones.contents(ZoneId::Hand(owner))
    }

    /// Applies one op (recording it); returns the created or moved-to object id, if any.
    pub fn apply(&mut self, op: Op) -> Option<ObjectId> {
        let out = self.exec(&op);
        self.recipe.push(op);
        out
    }

    fn exec(&mut self, op: &Op) -> Option<ObjectId> {
        let c = &mut self.c;
        match op {
            Op::Create {
                id,
                def,
                owner,
                req,
            } => {
                let card = CardId::new(self.next_card);
                self.next_card += 1;
                let mut req = *req;
                if req.to == ZoneKind::Library
                    && let Some(target) = self.lib_target.get(owner)
                {
                    let rank = |x: ObjectId| {
                        target
                            .iter()
                            .position(|&t| t == x)
                            .expect("target order lists every library object")
                    };
                    let mine = rank(*id);
                    let before = c
                        .zones
                        .contents(ZoneId::Library(*owner))
                        .into_iter()
                        .filter(|&o| rank(o) < mine)
                        .count();
                    req.position = Position::Index(before);
                }
                let got = c
                    .zones
                    .create_object(&mut c.ids, card, *owner, req)
                    .expect("create_object");
                assert_eq!(got, *id, "replay issues the recorded ObjectId");
                c.defs.insert(card, def.def());
                if req.to == ZoneKind::Battlefield {
                    let ctl = req.controller.unwrap_or(*owner);
                    c.permanents.enter(got, ctl, 1).expect("enter");
                    if req.face_down {
                        c.permanents.set_face_down(got, true).expect("face down");
                    }
                }
                Some(got)
            }
            Op::Tap(id) => {
                c.permanents.set_tapped(*id, true).expect("tap");
                None
            }
            Op::Remember(id) => {
                let token = format!("test.fork_memo_{:03}", id.get());
                c.memories
                    .get_mut_or_default(*id)
                    .set_choice("test.choice", ChoiceValue::CardName(token));
                None
            }
            Op::Move { id, req, observers } => {
                let before = *c.zones.object(*id).expect("object");
                capture_lki_on_move(
                    &c.zones,
                    &c.permanents,
                    &c.memories,
                    &self.provider,
                    &mut c.lki,
                    *id,
                    req,
                )
                .expect("capture lki");
                let moved = c
                    .zones
                    .move_object(&mut c.ids, *id, *req)
                    .expect("move_object");
                if moved.old != moved.new {
                    if moved.from.kind() == ZoneKind::Battlefield {
                        c.permanents.leave(moved.old).expect("leave");
                    }
                    if moved.to.kind() == ZoneKind::Battlefield {
                        let ctl = c.zones.object(moved.new).expect("present").controller;
                        c.permanents.enter(moved.new, ctl, 1).expect("enter");
                        if req.face_down {
                            c.permanents
                                .set_face_down(moved.new, true)
                                .expect("face down");
                        }
                    }
                }
                c.memories.apply_zone_change(&moved);
                c.knowledge
                    .on_move_observed(&c.zones, &before, &moved, observers)
                    .expect("on_move_observed");
                Some(moved.new)
            }
            Op::AddKnown(id, p) => {
                c.knowledge.add_known(&c.zones, *id, *p).expect("add_known");
                None
            }
            Op::RevealAll(id) => {
                c.knowledge
                    .reveal_to_all(&c.zones, *id)
                    .expect("reveal_to_all");
                None
            }
            Op::GrantLook(id, p) => {
                c.knowledge
                    .grant_look(&c.zones, *id, *p)
                    .expect("grant_look");
                None
            }
            Op::SetPos { viewer, owner, id } => {
                let i = c
                    .zones
                    .contents(ZoneId::Library(*owner))
                    .iter()
                    .position(|&o| o == *id)
                    .expect("in that library");
                c.knowledge
                    .set_position_known(&c.zones, *viewer, *owner, i, *id)
                    .expect("set_position_known");
                None
            }
            Op::Shuffle(owner) => {
                c.knowledge
                    .shuffle_library(&c.zones, *owner, &[])
                    .expect("shuffle_library");
                None
            }
            Op::SpellCast(p) => {
                c.events.history_mut().record_spell_cast(1, *p);
                None
            }
        }
    }

    /// Creates an object (recorded).
    pub fn create(&mut self, def: DefRef, owner: PlayerId, req: MoveRequest) -> ObjectId {
        let id = ObjectId::new(self.c.ids.last_issued() + 1);
        self.apply(Op::Create {
            id,
            def,
            owner,
            req,
        })
        .expect("created")
    }

    /// A catalog card on the bottom of `owner`'s library.
    pub fn lib(&mut self, def: usize, owner: PlayerId) -> ObjectId {
        self.create(DefRef::Catalog(def), owner, req_bottom(ZoneKind::Library))
    }
    pub fn hand_card(&mut self, def: usize, owner: PlayerId) -> ObjectId {
        self.create(
            DefRef::Catalog(def),
            owner,
            MoveRequest::new(ZoneKind::Hand),
        )
    }
    pub fn gy(&mut self, def: usize, owner: PlayerId, face_down: bool) -> ObjectId {
        let mut r = req_bottom(ZoneKind::Graveyard);
        r.face_down = face_down;
        self.create(DefRef::Catalog(def), owner, r)
    }
    pub fn bf(&mut self, def: usize, owner: PlayerId, ctl: PlayerId, face_down: bool) -> ObjectId {
        self.create(
            DefRef::Catalog(def),
            owner,
            MoveRequest {
                to: ZoneKind::Battlefield,
                position: Position::Top,
                face_down,
                controller: Some(ctl),
            },
        )
    }
    pub fn exile(&mut self, def: usize, owner: PlayerId, face_down: bool) -> ObjectId {
        let mut r = MoveRequest::new(ZoneKind::Exile);
        r.face_down = face_down;
        self.create(DefRef::Catalog(def), owner, r)
    }
    pub fn stack(
        &mut self,
        def: usize,
        owner: PlayerId,
        ctl: PlayerId,
        face_down: bool,
    ) -> ObjectId {
        self.create(
            DefRef::Catalog(def),
            owner,
            MoveRequest {
                to: ZoneKind::Stack,
                position: Position::Top,
                face_down,
                controller: Some(ctl),
            },
        )
    }
    pub fn add_known(&mut self, id: ObjectId, p: PlayerId) {
        self.apply(Op::AddKnown(id, p));
    }
    pub fn set_pos(&mut self, viewer: PlayerId, owner: PlayerId, id: ObjectId) {
        self.apply(Op::SetPos { viewer, owner, id });
    }
    pub fn shuffle(&mut self, owner: PlayerId) {
        self.apply(Op::Shuffle(owner));
    }

    pub fn finish(&self) -> ForkComponents {
        self.c.clone()
    }
}

pub fn req_bottom(kind: ZoneKind) -> MoveRequest {
    let mut r = MoveRequest::new(kind);
    r.position = Position::Bottom;
    r
}

/// Replays `recipe` from scratch; each library listed in `lib_target` ends in exactly that order
/// (same ObjectIds and CardIds as the original build).
pub fn replay(
    seed: u64,
    n_players: usize,
    recipe: &[Op],
    lib_target: BTreeMap<PlayerId, Vec<ObjectId>>,
) -> ForkComponents {
    let mut b = Builder::new(seed, n_players);
    b.lib_target = lib_target;
    for op in recipe {
        b.apply(op.clone());
    }
    b.c
}

// ---------------------------------------------------------------------------------------------
// random worlds
// ---------------------------------------------------------------------------------------------

/// Counters of the features random worlds exercised.
#[derive(Clone, Copy, Debug, Default)]
pub struct Features {
    pub revealed_opp_hand: u32,
    pub set_known_library: u32,
    pub position_known_own: u32,
    pub position_known_opp: u32,
    pub face_down_bf: u32,
    pub face_down_exile: u32,
    pub face_down_gy: u32,
    pub face_down_stack: u32,
    pub grant_look: u32,
    pub moves: u32,
    pub empty_library: u32,
    pub one_card_library: u32,
}

/// A random world with `n` players (2..=4 when `n` is `None`): random libraries (including
/// empty and one-card ones), hands, graveyards, battlefield (some face down, some controlled by
/// another player), exile (some face down with look permissions), stack, command zone, memory
/// entries, LKI from moves, history events, and random knowledge operations (reveals to one or
/// all players, looks at library tops and single positions, shuffles, set knowledge of library
/// cards, looks at face-down cards).
pub fn random_world(seed: u64, n: Option<usize>, f: &mut Features) -> Builder {
    let mut g = Gen::new(seed ^ 0xF0F0_1234_5678_9ABC);
    let n = n.unwrap_or_else(|| g.range(2, 4));
    let mut b = Builder::new(seed, n);
    let ps = b.players();
    let pick_def = |g: &mut Gen, seat: usize| -> usize {
        if g.chance(1, 5) {
            g.range(1, N_DEFS)
        } else {
            (seat % 3) * 4 + g.range(1, 4)
        }
    };
    for (seat, &p) in ps.iter().enumerate() {
        let others: Vec<PlayerId> = ps.iter().copied().filter(|&q| q != p).collect();
        let lib_n = match g.below(6) {
            0 => 0,
            1 => 1,
            _ => g.range(2, 8),
        };
        if lib_n == 0 {
            f.empty_library += 1;
        }
        if lib_n == 1 {
            f.one_card_library += 1;
        }
        for _ in 0..lib_n {
            let d = pick_def(&mut g, seat);
            b.lib(d, p);
        }
        for _ in 0..g.range(0, 4) {
            let d = pick_def(&mut g, seat);
            let id = b.hand_card(d, p);
            if g.chance(1, 4) {
                b.apply(Op::Remember(id));
            }
        }
        for _ in 0..g.range(0, 2) {
            let d = pick_def(&mut g, seat);
            b.gy(d, p, false);
        }
        if g.chance(1, 4) {
            let d = pick_def(&mut g, seat);
            b.gy(d, p, true);
            f.face_down_gy += 1;
        }
        for _ in 0..g.range(0, 2) {
            let d = pick_def(&mut g, seat);
            let ctl = if !others.is_empty() && g.chance(1, 4) {
                g.pick(&others)
            } else {
                p
            };
            let id = b.bf(d, p, ctl, false);
            if g.flip() {
                b.apply(Op::Tap(id));
            }
            if g.chance(1, 3) {
                b.apply(Op::Remember(id));
            }
        }
        for _ in 0..g.range(0, 2) {
            let d = pick_def(&mut g, seat);
            let ctl = if !others.is_empty() && g.chance(1, 3) {
                g.pick(&others)
            } else {
                p
            };
            let id = b.bf(d, p, ctl, true);
            f.face_down_bf += 1;
            if g.flip() {
                b.apply(Op::Remember(id));
            }
        }
        if g.chance(1, 3) {
            let d = pick_def(&mut g, seat);
            b.exile(d, p, false);
        }
        for _ in 0..g.range(0, 2) {
            let d = pick_def(&mut g, seat);
            let id = b.exile(d, p, true);
            f.face_down_exile += 1;
            if g.flip() {
                b.apply(Op::Remember(id));
            }
            if g.flip() {
                let who = g.pick(&ps);
                b.apply(Op::GrantLook(id, who));
                f.grant_look += 1;
            }
        }
        if g.chance(1, 4) {
            let d = pick_def(&mut g, seat);
            b.stack(d, p, p, false);
        }
        if g.chance(1, 4) {
            let d = pick_def(&mut g, seat);
            let ctl = g.pick(&ps);
            b.stack(d, p, ctl, true);
            f.face_down_stack += 1;
        }
        if g.chance(1, 6) {
            let d = pick_def(&mut g, seat);
            b.create(DefRef::Catalog(d), p, MoveRequest::new(ZoneKind::Command));
        }
        if g.flip() {
            b.apply(Op::SpellCast(p));
        }
    }
    // Moves (LKI, Memory and Knowledge upkeep).
    for _ in 0..g.range(0, 3) {
        let p = g.pick(&ps);
        match g.below(4) {
            0 => {
                let hand = b.hand(p);
                if !hand.is_empty() {
                    let id = g.pick(&hand);
                    b.apply(Op::Move {
                        id,
                        req: MoveRequest::new(ZoneKind::Graveyard),
                        observers: Vec::new(),
                    });
                    f.moves += 1;
                }
            }
            1 => {
                let hand = b.hand(p);
                if !hand.is_empty() {
                    let id = g.pick(&hand);
                    let mut r = MoveRequest::new(ZoneKind::Exile);
                    r.face_down = true;
                    b.apply(Op::Move {
                        id,
                        req: r,
                        observers: Vec::new(),
                    });
                    f.face_down_exile += 1;
                    f.moves += 1;
                }
            }
            _ => {
                let bf: Vec<ObjectId> =
                    b.c.zones
                        .contents(ZoneId::Battlefield)
                        .into_iter()
                        .filter(|&o| b.c.zones.object(o).expect("o").owner == p)
                        .collect();
                if !bf.is_empty() {
                    let id = g.pick(&bf);
                    b.apply(Op::Move {
                        id,
                        req: MoveRequest::new(ZoneKind::Graveyard),
                        observers: Vec::new(),
                    });
                    f.moves += 1;
                }
            }
        }
    }
    // Knowledge operations.
    for _ in 0..g.range(2, 9) {
        let owner = g.pick(&ps);
        let others: Vec<PlayerId> = ps.iter().copied().filter(|&q| q != owner).collect();
        let viewer = if others.is_empty() {
            owner
        } else {
            g.pick(&others)
        };
        match g.below(8) {
            0 => {
                let hand = b.hand(owner);
                if !hand.is_empty() {
                    let id = g.pick(&hand);
                    b.add_known(id, viewer);
                    f.revealed_opp_hand += 1;
                }
            }
            1 => {
                let hand = b.hand(owner);
                if !hand.is_empty() {
                    let id = g.pick(&hand);
                    b.apply(Op::RevealAll(id));
                    f.revealed_opp_hand += 1;
                }
            }
            2 => {
                let lib = b.library(owner);
                if !lib.is_empty() {
                    let n = g.range(1, lib.len().min(3));
                    for &id in lib.iter().take(n) {
                        b.set_pos(owner, owner, id);
                    }
                    f.position_known_own += 1;
                }
            }
            3 => {
                let lib = b.library(owner);
                if !lib.is_empty() {
                    let n = g.range(1, lib.len().min(2));
                    for &id in lib.iter().take(n) {
                        b.set_pos(viewer, owner, id);
                    }
                    f.position_known_opp += 1;
                }
            }
            4 => {
                let lib = b.library(owner);
                if !lib.is_empty() {
                    let id = g.pick(&lib);
                    b.set_pos(g.pick(&ps), owner, id);
                    if g.chance(2, 3) {
                        b.shuffle(owner);
                        f.set_known_library += 1;
                    }
                }
            }
            5 => {
                let lib = b.library(owner);
                if !lib.is_empty() {
                    let id = g.pick(&lib);
                    b.add_known(id, g.pick(&ps));
                    f.set_known_library += 1;
                }
            }
            6 => {
                let fd: Vec<ObjectId> =
                    b.c.zones
                        .contents(ZoneId::Exile)
                        .into_iter()
                        .filter(|&o| b.c.zones.object(o).expect("o").face_down)
                        .collect();
                if !fd.is_empty() {
                    let id = g.pick(&fd);
                    b.apply(Op::GrantLook(id, g.pick(&ps)));
                    f.grant_look += 1;
                }
            }
            _ => {
                let mut fd: Vec<ObjectId> = b.c.zones.contents(ZoneId::Battlefield);
                fd.extend(b.c.zones.contents(ZoneId::Graveyard(owner)));
                fd.extend(b.c.zones.contents(ZoneId::Stack));
                fd.retain(|&o| b.c.zones.object(o).expect("o").face_down);
                if !fd.is_empty() {
                    let id = g.pick(&fd);
                    b.add_known(id, g.pick(&ps));
                }
            }
        }
    }
    b
}

// ---------------------------------------------------------------------------------------------
// oracle helpers (from the public component APIs only)
// ---------------------------------------------------------------------------------------------

/// Every zone of `c`, per-player zones first in player order.
pub fn all_zones(c: &ForkComponents) -> Vec<ZoneId> {
    let mut z = Vec::new();
    for p in c.zones.players() {
        z.push(ZoneId::Library(p));
        z.push(ZoneId::Hand(p));
        z.push(ZoneId::Graveyard(p));
    }
    z.extend([
        ZoneId::Battlefield,
        ZoneId::Stack,
        ZoneId::Exile,
        ZoneId::Command,
    ]);
    z
}

pub fn identifies(c: &ForkComponents, p: PlayerId, id: ObjectId) -> bool {
    c.knowledge
        .can_identify(&c.zones, p, id)
        .expect("can_identify")
}

pub fn def_of(c: &ForkComponents, id: ObjectId) -> &CardDefinitionDSL {
    let card = c.zones.object(id).expect("object").card;
    c.defs.get(&card).expect("every card has a definition")
}

pub fn def_id_of(c: &ForkComponents, id: ObjectId) -> String {
    def_of(c, id).card_def_id.clone()
}

/// The unknown slots for `p`, per owner (ascending ObjectId).
pub fn unknown_slots(c: &ForkComponents, p: PlayerId) -> BTreeMap<PlayerId, Vec<ObjectId>> {
    let mut m: BTreeMap<PlayerId, Vec<ObjectId>> = BTreeMap::new();
    for id in c.zones.all_object_ids() {
        if !identifies(c, p, id) {
            let owner = c.zones.object(id).expect("object").owner;
            m.entry(owner).or_default().push(id);
        }
    }
    m
}

/// The cardDefId multiset of every card `owner` owns in a zone (its "true deck list").
pub fn truth_list(c: &ForkComponents, owner: PlayerId) -> BTreeMap<String, u32> {
    let mut m = BTreeMap::new();
    for id in c.zones.all_object_ids() {
        if c.zones.object(id).expect("object").owner == owner {
            *m.entry(def_id_of(c, id)).or_insert(0) += 1;
        }
    }
    m
}

/// The cardDefId multiset of `owner`'s cards that `p` identifies.
pub fn identified_counts(
    c: &ForkComponents,
    p: PlayerId,
    owner: PlayerId,
) -> BTreeMap<String, u32> {
    let mut m = BTreeMap::new();
    for id in c.zones.all_object_ids() {
        if c.zones.object(id).expect("object").owner == owner && identifies(c, p, id) {
            *m.entry(def_id_of(c, id)).or_insert(0) += 1;
        }
    }
    m
}

/// The multiset of cardDefIds of the given objects.
pub fn multiset(c: &ForkComponents, ids: &[ObjectId]) -> BTreeMap<String, u32> {
    let mut m = BTreeMap::new();
    for &id in ids {
        *m.entry(def_id_of(c, id)).or_insert(0) += 1;
    }
    m
}

pub fn size(m: &BTreeMap<String, u32>) -> usize {
    m.values().map(|&n| n as usize).sum()
}

pub fn is_sub_multiset(a: &BTreeMap<String, u32>, b: &BTreeMap<String, u32>) -> bool {
    a.iter()
        .all(|(k, &n)| n == 0 || b.get(k).copied().unwrap_or(0) >= n)
}

pub fn nonzero(m: &BTreeMap<String, u32>) -> BTreeMap<String, u32> {
    m.iter()
        .filter(|&(_, &n)| n > 0)
        .map(|(k, &n)| (k.clone(), n))
        .collect()
}

/// The list mode of a context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `deck_lists_open = true`: every owner's pool comes from its true list.
    Open,
    /// `deck_lists_open = false`: P's own list is exact; opponents' pools come from the prior.
    Closed,
}

pub const MODES: [Mode; 2] = [Mode::Open, Mode::Closed];

/// The brief's expected pool M_O (S5), or `Err` for an exact list with a negative count.
pub fn expected_pool(
    c: &ForkComponents,
    p: PlayerId,
    owner: PlayerId,
    ctx: &ForkContext,
) -> Result<BTreeMap<String, u32>, ForkError> {
    let exact = owner == p || ctx.deck_lists_open;
    let l = if exact {
        ctx.deck_lists
            .get(&owner)
            .ok_or(ForkError::MissingDeckList(owner))?
    } else {
        ctx.prior
            .lists
            .get(&owner)
            .ok_or(ForkError::MissingPrior(owner))?
    };
    let known = identified_counts(c, p, owner);
    let mut m = l.clone();
    for (k, &n) in &known {
        let have = i64::from(m.get(k).copied().unwrap_or(0));
        let left = have - i64::from(n);
        if left < 0 && exact {
            return Err(ForkError::DeckListMismatch(owner));
        }
        m.insert(k.clone(), u32::try_from(left.max(0)).expect("fits"));
    }
    Ok(nonzero(&m))
}

/// A consistent context for `c`: true lists for every player; in closed mode a prior per player
/// that is the true list plus random extra copies (so the pool is never too small).
pub fn consistent_ctx(c: &ForkComponents, mode: Mode, g: &mut Gen) -> ForkContext {
    let players = c.zones.players();
    let deck_lists: BTreeMap<PlayerId, BTreeMap<String, u32>> =
        players.iter().map(|&p| (p, truth_list(c, p))).collect();
    let mut prior = UnknownCardPrior::default();
    if mode == Mode::Closed {
        for &p in &players {
            let mut l = deck_lists[&p].clone();
            for _ in 0..g.range(0, 3) {
                *l.entry(def_id(g.range(1, N_DEFS))).or_insert(0) += g.range(1, 2) as u32;
            }
            prior.lists.insert(p, l);
        }
    }
    ForkContext {
        deck_lists_open: mode == Mode::Open,
        deck_lists,
        prior,
        catalog: catalog_map(),
    }
}

pub fn req(p: PlayerId, salt: u64) -> ForkRequest {
    ForkRequest {
        determinize_for: Some(p),
        fork_salt: salt,
    }
}

pub fn fork(c: &ForkComponents, p: PlayerId, salt: u64, ctx: &ForkContext) -> ForkComponents {
    fork_components(c, &req(p, salt), ctx)
        .unwrap_or_else(|e| panic!("fork for {p:?} salt {salt}: {e:?}"))
}

// ---------------------------------------------------------------------------------------------
// views (state_hash ignored)
// ---------------------------------------------------------------------------------------------

pub fn view_of(c: &ForkComponents, viewer: Viewer) -> RedactedGameStateView {
    let src = ViewSource::new(
        &c.game,
        &c.zones,
        &c.permanents,
        &c.memories,
        &c.knowledge,
        &c.defs,
    );
    let mut v = project_view(&src, viewer).expect("project_view");
    v.state_hash = String::new();
    v
}

/// `position_known` of every viewer for every library is consistent with the zone contents.
pub fn positions_consistent(c: &ForkComponents) -> Vec<String> {
    let mut bad = Vec::new();
    for v in c.zones.players() {
        for o in c.zones.players() {
            let lib = c.zones.contents(ZoneId::Library(o));
            for (i, id) in c.knowledge.position_known(&c.zones, v, o) {
                if lib.get(i) != Some(&id) {
                    bad.push(format!(
                        "viewer {v:?} library {o:?}: {id:?} not at index {i}"
                    ));
                }
            }
        }
    }
    bad
}

// ---------------------------------------------------------------------------------------------
// the S3 / S4 / S5 / S6 checker
// ---------------------------------------------------------------------------------------------

/// Every S3, S4, S5 and S6 obligation for a successful fork of `parent` for `p` with `ctx`
/// (and the S2 rule that nothing of `game` but the PRNG changes). Returns the violations.
pub fn check_fork(
    parent: &ForkComponents,
    fork: &ForkComponents,
    p: PlayerId,
    ctx: &ForkContext,
) -> Vec<String> {
    let mut bad = Vec::new();
    // S3: objects, records, ids.
    let ids = parent.zones.all_object_ids();
    if fork.zones.all_object_ids() != ids {
        bad.push("S3: the set of ObjectIds changed".to_string());
        return bad;
    }
    if fork.ids != parent.ids {
        bad.push("S3: the id generator changed".to_string());
    }
    for &id in &ids {
        if fork.zones.object(id) != parent.zones.object(id) {
            bad.push(format!("S3: record of {id:?} changed"));
        }
    }
    // Game: only the PRNG may change.
    let mut g = fork.game.clone();
    *g.prng_mut() = parent.game.prng().clone();
    if g != parent.game {
        bad.push("game state changed beyond the PRNG".to_string());
    }
    // S6: other zones untouched; libraries are permutations with P's known positions kept.
    for z in all_zones(parent) {
        let a = parent.zones.contents(z);
        let b = fork.zones.contents(z);
        if let ZoneId::Library(o) = z {
            let sa: BTreeSet<_> = a.iter().copied().collect();
            let sb: BTreeSet<_> = b.iter().copied().collect();
            if a.len() != b.len() || sa != sb {
                bad.push(format!("S6: library of {o:?} is not a permutation"));
            }
            let kp = parent.knowledge.position_known(&parent.zones, p, o);
            let kf = fork.knowledge.position_known(&fork.zones, p, o);
            if kp != kf {
                bad.push(format!("S4: position_known({p:?}, {o:?}) changed"));
            }
            for (&i, &id) in &kp {
                if b.get(i) != Some(&id) {
                    bad.push(format!("S6: position-known {id:?} left index {i}"));
                }
            }
        } else if a != b {
            bad.push(format!("S6: zone {z:?} contents/order changed"));
        }
    }
    // S4: knowledge projection, KnownTo membership, identified objects' data.
    let pp = parent.knowledge.project(&parent.zones, p).expect("project");
    let pf = fork.knowledge.project(&fork.zones, p).expect("project");
    if pp != pf {
        bad.push("S4: knowledge.project changed".to_string());
    }
    for &id in &ids {
        let kp = parent
            .knowledge
            .known_to(&parent.zones, id)
            .expect("known_to");
        let kf = fork.knowledge.known_to(&fork.zones, id).expect("known_to");
        if kp.contains(&p) != kf.contains(&p) {
            bad.push(format!("S4: {p:?} membership in known_to({id:?}) changed"));
        }
        let ip = identifies(parent, p, id);
        if ip != identifies(fork, p, id) {
            bad.push(format!("S4: identification of {id:?} changed"));
        }
        if ip {
            if def_of(parent, id) != def_of(fork, id) {
                bad.push(format!("S4: definition of identified {id:?} changed"));
            }
            if parent.permanents.get(id) != fork.permanents.get(id) {
                bad.push(format!("S4: permanent data of identified {id:?} changed"));
            }
            if parent.memories.get(id) != fork.memories.get(id) {
                bad.push(format!("S4: memory of identified {id:?} changed"));
            }
        }
    }
    for lid in parent.lki.ids() {
        let card = parent.lki.get(lid).expect("lki").card();
        let now = parent.zones.object_of_card(card);
        if now.is_some_and(|o| identifies(parent, p, o)) && parent.lki.get(lid) != fork.lki.get(lid)
        {
            bad.push(format!("S4: LKI {lid:?} of an identified card changed"));
        }
    }
    if view_of(parent, Viewer::Player(p)) != view_of(fork, Viewer::Player(p)) {
        bad.push(format!("S4: project_view for {p:?} changed"));
    }
    // S5: unknown identities.
    let slots = unknown_slots(parent, p);
    for (&o, s) in &slots {
        let got = multiset(fork, s);
        match expected_pool(parent, p, o, ctx) {
            Ok(m) => {
                if !is_sub_multiset(&got, &m) {
                    bad.push(format!(
                        "S5: owner {o:?} sample {got:?} not within pool {m:?}"
                    ));
                }
                if size(&m) == s.len() && nonzero(&got) != m {
                    bad.push(format!(
                        "S5: owner {o:?} sample {got:?} != exact pool {m:?}"
                    ));
                }
            }
            Err(e) => bad.push(format!(
                "S5: expected an error {e:?} but the fork succeeded"
            )),
        }
        for &id in s {
            let d = def_of(fork, id);
            if ctx.catalog.get(&d.card_def_id) != Some(d) {
                bad.push(format!(
                    "S5: sampled {id:?} definition is not catalog[{}]",
                    d.card_def_id
                ));
            }
        }
    }
    // S8: every viewer's positions consistent.
    bad.extend(positions_consistent(fork));
    bad
}
