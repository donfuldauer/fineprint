// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the `fineprint_core::view` spec tests (REQ-NET-001, REQ-NET-002,
//! REQ-CORE-004). Black-box: written from the FP-078 work-item brief only.
//!
//! Each `spec_view_*.rs` test file includes this file with `#[path]`; on its own it is an empty
//! test target. Every card is a synthetic definition with a neutral, fixed-width id
//! (`test.card_aNN`) and name (`test.name_bNN`), so no id or name is a substring of another
//! (R5). All randomness comes from `SplitMix64` seeded with literals (R3); nothing reads a clock
//! (R7).
//!
//! The leak checker ([`check_view`]) treats the view under test as a black box: it parses the
//! serialized JSON / MessagePack into `serde_json::Value` and compares it with an oracle built
//! either from the real components (`Knowledge::can_identify`, `Knowledge::position_known`,
//! `Zones`) or, for facade games, from the omniscient state and the history of accepted
//! mulligan decisions, never from the projection being checked.
//!
//! Readings chosen where the brief leaves room (most protective of hidden information, R8):
//! - The `OBJ_<n>` id of a face-down object in a PUBLIC zone (battlefield, stack, exile,
//!   graveyard, command) may appear (its existence is public; DECISIONS "#25 FP-024: The view
//!   exposes library knowledge as a set of CardIds"); its `CARD_<n>`, cardDefId, name,
//!   definitionHash and memory may not, unless the viewer can identify it.
//! - The `OBJ_<n>` / `CARD_<n>` of an object in an opponent's hand or in any library may appear
//!   only for a card of the viewer's OWN library whose position the viewer knows (inside
//!   `knownPositions`); every other hidden-zone entry uses an opaque slot id (reconciliation in
//!   the brief), even when the viewer can identify the card.
//! - Slot ids must not have the `OBJ_<n>` form at all.
//! - `definitionHash` may be the bare hex digest or `sha256:` followed by it.
//! - A face-down object identified by its controller shows its `cardDefId`; its evaluated
//!   `name` is not asserted (its characteristics are the face-down ones).

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
use fineprint_base::prng::SplitMix64;
use fineprint_core::api::{
    ApiError, IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine, StepResult,
};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest, RequestId};
use fineprint_core::format::{DeckEntry, DeckSubmission, FormatConfig, TimeoutPolicy, preset};
use fineprint_core::knowledge::Knowledge;
use fineprint_core::memory::{ChoiceValue, MemoryTable};
use fineprint_core::permanent::Permanents;
use fineprint_core::state::GameState;
use fineprint_core::view::{
    OmniscientGameState, RedactedGameStateView, ViewSource, Viewer, omniscient_state, project_view,
};
use fineprint_core::zones::{MoveRequest, Position, ZoneId, ZoneKind, Zones, ZonesConfig};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------
// ids and wire strings
// ---------------------------------------------------------------------------------------------

pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);

/// `PLAYER_<n>` (brief: wire id strings).
pub fn pstr(p: PlayerId) -> String {
    format!("PLAYER_{}", p.get())
}

/// `OBJ_<n>`.
pub fn ostr(id: ObjectId) -> String {
    format!("OBJ_{}", id.get())
}

/// `CARD_<n>`.
pub fn cstr(c: CardId) -> String {
    format!("CARD_{}", c.get())
}

/// Parses `<prefix><n>` into `n`.
pub fn parse_id(s: &str, prefix: &str) -> Option<u64> {
    let rest = s.strip_prefix(prefix)?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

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
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| (self.next_u64() >> 32) as u8).collect()
    }
    pub fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len())]
    }
}

// ---------------------------------------------------------------------------------------------
// synthetic definitions (R5)
// ---------------------------------------------------------------------------------------------

const TEMPLATE: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");

/// Number of distinct synthetic definitions of the catalog.
pub const N_DEFS: usize = 12;

/// `test.card_aNN` for `i` in `1..=N_DEFS` (fixed width: never a substring of another).
pub fn def_id(i: usize) -> String {
    format!("test.card_a{i:02}")
}

/// `test.name_bNN`.
pub fn def_name(i: usize) -> String {
    format!("test.name_b{i:02}")
}

/// A sealed synthetic vanilla creature definition number `i` with the given support status.
pub fn synth_def(i: usize, status: SupportStatus) -> CardDefinitionDSL {
    let mut d = CardDefinitionDSL::from_json(TEMPLATE.as_bytes()).expect("template loads");
    d.card_def_id = def_id(i);
    for f in &mut d.faces {
        f.name = def_name(i);
    }
    d.support_status = status;
    d.known_gaps = if status == SupportStatus::Partial {
        Some(vec!["test gap".to_string()])
    } else {
        None
    };
    let d = d.seal().expect("seal");
    d.verify_hash().expect("sealed definition verifies");
    d
}

/// The catalog `1..=N_DEFS` (all AUTO_PARSED), index 0 is definition 1.
pub fn catalog() -> Vec<CardDefinitionDSL> {
    (1..=N_DEFS)
        .map(|i| synth_def(i, SupportStatus::AutoParsed))
        .collect()
}

/// Literal rules-text placeholder of the ability definition (synthetic, not rules text).
pub const ABILITY_TEXT: [&str; 3] = ["test ability 0", "test ability 1", "test ability 2"];

/// A sealed synthetic creature `test.card_c01` / `test.name_d01` with a TRIGGERED (`a0`), an
/// ACTIVATED (`a1`, cost: tap) and a KEYWORD (`a2`, FLYING) ability, each with a text span.
pub fn ability_def() -> CardDefinitionDSL {
    let mut v: Value = serde_json::from_str(TEMPLATE).expect("template json");
    v["cardDefId"] = json!("test.card_c01");
    v["faces"][0]["name"] = json!("test.name_d01");
    v["faces"][0]["text"] = json!([
        {"id": "t0", "kind": "LITERAL", "text": ABILITY_TEXT[0]},
        {"id": "t1", "kind": "LITERAL", "text": ABILITY_TEXT[1]},
        {"id": "t2", "kind": "LITERAL", "text": ABILITY_TEXT[2]}
    ]);
    v["faces"][0]["abilities"] = json!([
        {"abilityId": "a0", "kind": "TRIGGERED",
         "trigger": {"mode": "EVENT", "event": {"kind": "DIES"}}, "effect": [], "textSpan": [0, 0]},
        {"abilityId": "a1", "kind": "ACTIVATED", "cost": [{"cost": "TAP_SOURCE"}],
         "effect": [], "textSpan": [1, 1]},
        {"abilityId": "a2", "kind": "KEYWORD", "keyword": "FLYING", "textSpan": [2, 2]}
    ]);
    let d: CardDefinitionDSL = serde_json::from_value(v).expect("ability definition decodes");
    d.seal().expect("seal")
}

/// The wire string of a support status, as the definition serializes it.
pub fn status_str(d: &CardDefinitionDSL) -> String {
    serde_json::to_value(d).expect("serialize")["supportStatus"]
        .as_str()
        .expect("string")
        .to_string()
}

/// Whether a view's `definitionHash` names the definition hash `hex` (bare or `sha256:`).
pub fn hash_matches(v: &Value, hex: &str) -> bool {
    v.as_str()
        .is_some_and(|s| s == hex || s.strip_prefix("sha256:") == Some(hex))
}

// ---------------------------------------------------------------------------------------------
// direct-component worlds (ViewSource)
// ---------------------------------------------------------------------------------------------

/// A world built from the public component APIs.
pub struct World {
    pub game: GameState,
    pub zones: Zones,
    pub ids: IdGenerator<ObjectId>,
    pub perms: Permanents,
    pub mem: MemoryTable,
    pub k: Knowledge,
    pub defs: BTreeMap<CardId, CardDefinitionDSL>,
    pub catalog: Vec<CardDefinitionDSL>,
    /// Unique memory token per object that has one (a chosen card name `test.memo_eNNN`).
    pub memo: BTreeMap<ObjectId, String>,
    next_card: u64,
}

impl World {
    /// A two-player world (players 1 and 2, life 20), turn 3, P1 active with priority.
    pub fn new(seed: u64) -> World {
        let mut game = GameState::new(seed, 2, 20).expect("game state");
        game.set_turn_number(3);
        game.set_active_player(Some(P1)).expect("active");
        game.set_priority_player(Some(P1)).expect("priority");
        let players = game.turn_order().to_vec();
        assert_eq!(players, vec![P1, P2]);
        World {
            game,
            zones: Zones::new(&players, ZonesConfig::default()),
            ids: IdGenerator::new(),
            perms: Permanents::new(),
            mem: MemoryTable::new(),
            k: Knowledge::new(),
            defs: BTreeMap::new(),
            catalog: catalog(),
            memo: BTreeMap::new(),
            next_card: 1,
        }
    }

    pub fn players(&self) -> Vec<PlayerId> {
        self.zones.players()
    }

    pub fn fresh_card(&mut self) -> CardId {
        let c = CardId::new(self.next_card);
        self.next_card += 1;
        c
    }

    /// Creates an object of catalog definition `def` (1-based) owned by `owner`.
    pub fn put(&mut self, def: usize, owner: PlayerId, req: MoveRequest) -> ObjectId {
        let d = self.catalog[def - 1].clone();
        self.put_def(d, owner, req)
    }

    /// Creates an object of definition `d`; battlefield objects also enter `Permanents` (and
    /// are made face down there when `req.face_down`).
    pub fn put_def(&mut self, d: CardDefinitionDSL, owner: PlayerId, req: MoveRequest) -> ObjectId {
        let card = self.fresh_card();
        self.put_card(card, d, owner, req)
    }

    pub fn put_card(
        &mut self,
        card: CardId,
        d: CardDefinitionDSL,
        owner: PlayerId,
        req: MoveRequest,
    ) -> ObjectId {
        let id = self
            .zones
            .create_object(&mut self.ids, card, owner, req)
            .expect("create_object");
        self.defs.insert(card, d);
        if req.to == ZoneKind::Battlefield {
            let ctl = req.controller.unwrap_or(owner);
            self.perms
                .enter(id, ctl, self.game.turn().turn_number())
                .expect("enter");
            if req.face_down {
                self.perms.set_face_down(id, true).expect("face down");
            }
        }
        id
    }

    pub fn at(kind: ZoneKind) -> MoveRequest {
        MoveRequest::new(kind)
    }

    pub fn bottom(kind: ZoneKind) -> MoveRequest {
        let mut r = MoveRequest::new(kind);
        r.position = Position::Bottom;
        r
    }

    pub fn face_down(kind: ZoneKind, controller: Option<PlayerId>) -> MoveRequest {
        MoveRequest {
            to: kind,
            position: Position::Top,
            face_down: true,
            controller,
        }
    }

    pub fn controlled(kind: ZoneKind, controller: PlayerId) -> MoveRequest {
        MoveRequest {
            to: kind,
            position: Position::Top,
            face_down: false,
            controller: Some(controller),
        }
    }

    /// Gives `id` a memory entry with a unique token.
    pub fn remember(&mut self, id: ObjectId) -> String {
        let token = format!("test.memo_e{:03}", id.get());
        self.mem
            .get_mut_or_default(id)
            .set_choice("test.choice", ChoiceValue::CardName(token.clone()));
        self.memo.insert(id, token.clone());
        token
    }

    pub fn library(&self, owner: PlayerId) -> Vec<ObjectId> {
        self.zones.contents(ZoneId::Library(owner))
    }

    pub fn hand(&self, owner: PlayerId) -> Vec<ObjectId> {
        self.zones.contents(ZoneId::Hand(owner))
    }

    pub fn source(&self) -> ViewSource<'_> {
        ViewSource::new(
            &self.game,
            &self.zones,
            &self.perms,
            &self.mem,
            &self.k,
            &self.defs,
        )
    }

    pub fn view(&self, viewer: Viewer) -> RedactedGameStateView {
        project_view(&self.source(), viewer).expect("project_view")
    }

    pub fn omni(&self) -> OmniscientGameState {
        omniscient_state(&self.source()).expect("omniscient_state")
    }

    pub fn viewers(&self) -> Vec<Viewer> {
        let mut v: Vec<Viewer> = self.players().into_iter().map(Viewer::Player).collect();
        v.push(Viewer::Spectator);
        v
    }

    /// The oracle of `viewer` from the real components: identification is exactly
    /// `Knowledge::can_identify` for a player, public face-up for the spectator; positions are
    /// `Knowledge::position_known(viewer, viewer)`.
    pub fn oracle(&self, viewer: Viewer) -> Oracle {
        let vp = match viewer {
            Viewer::Player(p) => Some(p),
            Viewer::Spectator => None,
        };
        let mut objects = Vec::new();
        let players = self.game.turn_order().to_vec();
        let mut zones: Vec<(ZoneId, Place)> = Vec::new();
        for &p in &players {
            zones.push((ZoneId::Library(p), Place::Library(p.get())));
            zones.push((ZoneId::Hand(p), Place::Hand(p.get())));
            zones.push((ZoneId::Graveyard(p), Place::Graveyard(p.get())));
        }
        zones.push((ZoneId::Battlefield, Place::Battlefield));
        zones.push((ZoneId::Stack, Place::Stack));
        zones.push((ZoneId::Exile, Place::Exile));
        zones.push((ZoneId::Command, Place::Command));
        for (zid, place) in zones {
            for (index, id) in self.zones.contents(zid).into_iter().enumerate() {
                let r = *self.zones.object(id).expect("object");
                let d = &self.defs[&r.card];
                let identifiable = match vp {
                    Some(p) => self
                        .k
                        .can_identify(&self.zones, p, id)
                        .expect("can_identify"),
                    None => r.zone.kind().is_public() && !r.face_down,
                };
                objects.push(OObj {
                    id: id.get(),
                    card: r.card.get(),
                    def_id: d.card_def_id.clone(),
                    name: d.faces[0].name.clone(),
                    hash: d.definition_hash.clone(),
                    place,
                    index,
                    owner: r.owner.get(),
                    face_down: r.face_down,
                    identifiable,
                    memo: self.memo.get(&id).cloned(),
                });
            }
        }
        let positions = match vp {
            Some(p) => self
                .k
                .position_known(&self.zones, p, p)
                .into_iter()
                .map(|(i, o)| (i, o.get()))
                .collect(),
            None => BTreeMap::new(),
        };
        Oracle {
            viewer: vp.map(PlayerId::get),
            players: players.iter().map(|p| p.get()).collect(),
            objects,
            positions,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// random worlds (requirements D, E and F over ViewSource)
// ---------------------------------------------------------------------------------------------

/// Counters of the hidden-information paths a random world exercised.
#[derive(Clone, Copy, Debug, Default)]
pub struct Paths {
    pub reveal_hand_to_one: u32,
    pub reveal_to_all: u32,
    pub look_top: u32,
    pub look_opponent_library: u32,
    pub shuffle: u32,
    pub face_down_permanent: u32,
    pub hidden_exile: u32,
    pub grant_look: u32,
}

impl Paths {
    pub fn min(&self) -> u32 {
        [
            self.reveal_hand_to_one,
            self.reveal_to_all,
            self.look_top,
            self.look_opponent_library,
            self.shuffle,
            self.face_down_permanent,
            self.hidden_exile,
            self.grant_look,
        ]
        .into_iter()
        .min()
        .unwrap_or(0)
    }
}

/// A random two-player world: random libraries, hands, public objects (some face down), memory
/// entries, and random knowledge operations (reveal to one player, reveal to all, look at the
/// top of a library and record the positions, look at an opponent's library, shuffle, grant a
/// look at a face-down exiled card). Seat 1 draws its cards from definitions 1..=6, seat 2 from
/// 7..=12, with an occasional shared definition.
pub fn random_world(seed: u64, paths: &mut Paths) -> World {
    let mut g = Gen::new(seed);
    let mut w = World::new(seed);
    let ps = w.players();
    let pick_def = |g: &mut Gen, seat: usize| -> usize {
        if g.chance(1, 8) {
            g.range(1, N_DEFS)
        } else {
            seat * 6 + g.range(1, 6)
        }
    };
    for (seat, &p) in ps.iter().enumerate() {
        for _ in 0..g.range(2, 8) {
            let d = pick_def(&mut g, seat);
            w.put(d, p, World::bottom(ZoneKind::Library));
        }
        for _ in 0..g.range(1, 5) {
            let d = pick_def(&mut g, seat);
            let id = w.put(d, p, World::at(ZoneKind::Hand));
            if g.chance(1, 4) {
                w.remember(id);
            }
        }
        for _ in 0..g.range(0, 3) {
            let d = pick_def(&mut g, seat);
            w.put(d, p, World::bottom(ZoneKind::Graveyard));
        }
        for _ in 0..g.range(0, 3) {
            let d = pick_def(&mut g, seat);
            let ctl = if g.chance(1, 5) { ps[1 - seat] } else { p };
            let id = w.put(d, p, World::controlled(ZoneKind::Battlefield, ctl));
            if g.flip() {
                w.perms.set_tapped(id, true).expect("tap");
            }
            if g.chance(1, 3) {
                w.remember(id);
            }
        }
        // Face-down permanents (CR 708.5: the controller may look at them).
        for _ in 0..g.range(0, 2) {
            let d = pick_def(&mut g, seat);
            let ctl = if g.chance(1, 4) { ps[1 - seat] } else { p };
            let id = w.put(d, p, World::face_down(ZoneKind::Battlefield, Some(ctl)));
            if g.flip() {
                w.remember(id);
            }
            paths.face_down_permanent += 1;
        }
        for _ in 0..g.range(0, 2) {
            let d = pick_def(&mut g, seat);
            w.put(d, p, World::at(ZoneKind::Exile));
        }
        // Hidden exile: face down, with a look permission for a random player sometimes.
        for _ in 0..g.range(1, 2) {
            let d = pick_def(&mut g, seat);
            let id = w.put(d, p, World::face_down(ZoneKind::Exile, None));
            if g.flip() {
                w.remember(id);
            }
            paths.hidden_exile += 1;
            if g.flip() {
                let who = g.pick(&ps);
                w.k.grant_look(&w.zones, id, who).expect("grant_look");
                paths.grant_look += 1;
            }
        }
        if g.chance(1, 4) {
            let d = pick_def(&mut g, seat);
            w.put(d, p, World::controlled(ZoneKind::Stack, p));
        }
        if g.chance(1, 6) {
            let d = pick_def(&mut g, seat);
            w.put(d, p, World::at(ZoneKind::Command));
        }
    }
    // Knowledge operations, in random order and number.
    for _ in 0..g.range(2, 7) {
        let owner = g.pick(&ps);
        let other = if owner == ps[0] { ps[1] } else { ps[0] };
        match g.below(4) {
            0 => {
                let hand = w.hand(owner);
                if let Some(&id) = hand.get(g.below(hand.len())) {
                    w.k.add_known(&w.zones, id, other).expect("add_known");
                    paths.reveal_hand_to_one += 1;
                }
            }
            1 => {
                let hand = w.hand(owner);
                if let Some(&id) = hand.get(g.below(hand.len())) {
                    w.k.reveal_to_all(&w.zones, id).expect("reveal_to_all");
                    paths.reveal_to_all += 1;
                }
            }
            2 => {
                // The owner looks at the top n cards and knows their positions.
                let lib = w.library(owner);
                let n = g.range(1, lib.len().min(3));
                for (i, &id) in lib.iter().take(n).enumerate() {
                    w.k.set_position_known(&w.zones, owner, owner, i, id)
                        .expect("set_position_known");
                }
                paths.look_top += 1;
                if g.chance(1, 3) {
                    w.k.shuffle_library(&w.zones, owner, &[]).expect("shuffle");
                    paths.shuffle += 1;
                }
            }
            _ => {
                // The opponent looks at a card of the owner's library (and a position).
                let lib = w.library(owner);
                let i = g.below(lib.len());
                w.k.set_position_known(&w.zones, other, owner, i, lib[i])
                    .expect("set_position_known");
                paths.look_opponent_library += 1;
                if g.flip() {
                    w.k.shuffle_library(&w.zones, owner, &[]).expect("shuffle");
                    paths.shuffle += 1;
                }
            }
        }
    }
    w
}

// ---------------------------------------------------------------------------------------------
// the oracle
// ---------------------------------------------------------------------------------------------

/// Where an object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Hand(u64),
    Library(u64),
    Graveyard(u64),
    Battlefield,
    Stack,
    Exile,
    Command,
}

impl Place {
    /// The view array or entry of the place: (zones key, player key if per-player).
    pub fn keys(self) -> (&'static str, Option<String>) {
        match self {
            Place::Hand(p) => ("hands", Some(format!("PLAYER_{p}"))),
            Place::Library(p) => ("libraries", Some(format!("PLAYER_{p}"))),
            Place::Graveyard(p) => ("graveyards", Some(format!("PLAYER_{p}"))),
            Place::Battlefield => ("battlefield", None),
            Place::Stack => ("stack", None),
            Place::Exile => ("exile", None),
            Place::Command => ("command", None),
        }
    }
    pub fn is_public(self) -> bool {
        !matches!(self, Place::Hand(_) | Place::Library(_))
    }
}

/// One object of the truth.
#[derive(Clone, Debug)]
pub struct OObj {
    pub id: u64,
    pub card: u64,
    pub def_id: String,
    pub name: String,
    pub hash: String,
    pub place: Place,
    /// Index in its zone's container order (0 = top of a library).
    pub index: usize,
    pub owner: u64,
    pub face_down: bool,
    /// Whether the viewer may identify it.
    pub identifiable: bool,
    pub memo: Option<String>,
}

/// What the viewer is entitled to, derived independently of the view under test.
#[derive(Clone, Debug)]
pub struct Oracle {
    /// `None` for the spectator.
    pub viewer: Option<u64>,
    /// Players in turn order.
    pub players: Vec<u64>,
    pub objects: Vec<OObj>,
    /// The viewer's known positions in its OWN library: index to object id.
    pub positions: BTreeMap<usize, u64>,
}

impl Oracle {
    pub fn count(&self, place: Place) -> usize {
        self.objects.iter().filter(|o| o.place == place).count()
    }

    pub fn in_place(&self, place: Place) -> Vec<&OObj> {
        let mut v: Vec<&OObj> = self.objects.iter().filter(|o| o.place == place).collect();
        v.sort_by_key(|o| o.index);
        v
    }

    pub fn by_id(&self, id: u64) -> Option<&OObj> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// Whether the object's `OBJ_<n>` may appear: public-zone objects (face down included:
    /// existence is public), the viewer's own hand, and cards of the viewer's own library at a
    /// position it knows.
    pub fn exposes_obj(&self, o: &OObj) -> bool {
        match o.place {
            Place::Hand(owner) => self.viewer == Some(owner),
            Place::Library(owner) => {
                self.viewer == Some(owner) && self.positions.get(&o.index) == Some(&o.id)
            }
            _ => true,
        }
    }

    /// Whether the object's `CARD_<n>` may appear.
    pub fn exposes_card(&self, o: &OObj) -> bool {
        o.identifiable && self.exposes_obj(o)
    }

    /// Definition tokens (cardDefId, name, definitionHash) visible through some identifiable
    /// object.
    pub fn allowed_strings(&self) -> BTreeSet<String> {
        let mut s = BTreeSet::new();
        for o in self.objects.iter().filter(|o| o.identifiable) {
            s.insert(o.def_id.clone());
            s.insert(o.name.clone());
            s.insert(o.hash.clone());
        }
        s
    }

    /// The forbidden plain-string tokens of every object the viewer cannot identify, with the
    /// object they belong to.
    pub fn forbidden_strings(&self) -> Vec<(String, u64)> {
        let allowed = self.allowed_strings();
        let mut out = Vec::new();
        for o in self.objects.iter().filter(|o| !o.identifiable) {
            for t in [&o.def_id, &o.name, &o.hash] {
                if !allowed.contains(t) {
                    out.push((t.clone(), o.id));
                }
            }
            if let Some(m) = &o.memo {
                out.push((m.clone(), o.id));
            }
        }
        out
    }

    pub fn players_keys(&self) -> Vec<String> {
        self.players.iter().map(|p| format!("PLAYER_{p}")).collect()
    }
}

// ---------------------------------------------------------------------------------------------
// JSON walking helpers
// ---------------------------------------------------------------------------------------------

/// Every string of `v`, map keys included.
pub fn all_strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|x| all_strings(x, out)),
        Value::Object(m) => {
            for (k, x) in m {
                out.push(k);
                all_strings(x, out);
            }
        }
        _ => {}
    }
}

/// Every `<prefix><digits>` occurrence inside `s` (not preceded by an ASCII alphanumeric).
pub fn id_tokens(s: &str, prefix: &str) -> Vec<u64> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = s[from..].find(prefix) {
        let start = from + pos;
        let mut end = start + prefix.len();
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
        }
        let preceded = start > 0 && b[start - 1].is_ascii_alphanumeric();
        if end > start + prefix.len()
            && !preceded
            && let Ok(n) = s[start + prefix.len()..end].parse()
        {
            out.push(n);
        }
        from = start + prefix.len();
    }
    out
}

fn idish_key(k: &str) -> bool {
    k.ends_with("Id")
        || k.ends_with("Ids")
        || k == "id"
        || matches!(
            k,
            "attachedTo" | "attachments" | "blocking" | "attacking" | "blocked"
        )
}

/// Every integer that is the value (or an element of the array value) of an id-like key.
pub fn id_ints(v: &Value, out: &mut Vec<u64>) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| id_ints(x, out)),
        Value::Object(m) => {
            for (k, x) in m {
                if idish_key(k) {
                    match x {
                        Value::Number(n) => out.extend(n.as_u64()),
                        Value::Array(a) => out.extend(a.iter().filter_map(Value::as_u64)),
                        _ => {}
                    }
                }
                id_ints(x, out);
            }
        }
        _ => {}
    }
}

/// Whether `needle` occurs in `hay`.
pub fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// `null` or absent.
pub fn is_nullish(v: &Value) -> bool {
    v.is_null()
}

/// Absent, null, empty object or empty array.
pub fn is_empty_like(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Object(m) => m.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

/// The array at `zones.<key>[.<player>]`.
pub fn zone_array(view: &Value, place: Place) -> Option<&Vec<Value>> {
    let (key, pk) = place.keys();
    let z = &view["zones"][key];
    match pk {
        Some(p) => z[p.as_str()].as_array(),
        None => z.as_array(),
    }
}

/// The `objectId` string of an entry (or `slotId` when present instead).
pub fn entry_id(e: &Value) -> Option<&str> {
    e["objectId"].as_str()
}

/// Parses a view JSON text.
pub fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("view JSON parses")
}

/// The redacted view as (JSON value, JSON text, MessagePack bytes, JSON value decoded from the
/// MessagePack bytes through `from_msgpack`). Asserts both round trips.
pub fn encodings(v: &RedactedGameStateView) -> (Value, String, Vec<u8>, Value) {
    let text = v.to_json().expect("to_json");
    let mp = v.to_msgpack().expect("to_msgpack");
    let back_j = RedactedGameStateView::from_json(&text).expect("from_json of to_json");
    assert_eq!(&back_j, v, "from_json(to_json(v)) == v");
    let back_m = RedactedGameStateView::from_msgpack(&mp).expect("from_msgpack of to_msgpack");
    assert_eq!(&back_m, v, "from_msgpack(to_msgpack(v)) == v");
    let mval = parse(&back_m.to_json().expect("to_json"));
    (parse(&text), text, mp, mval)
}

/// The omniscient state as JSON value; asserts both round trips.
pub fn omni_json(o: &OmniscientGameState) -> Value {
    let text = o.to_json().expect("to_json");
    let mp = o.to_msgpack().expect("to_msgpack");
    assert_eq!(
        &OmniscientGameState::from_json(&text).expect("from_json"),
        o,
        "omniscient JSON round trip"
    );
    assert_eq!(
        &OmniscientGameState::from_msgpack(&mp).expect("from_msgpack"),
        o,
        "omniscient MessagePack round trip"
    );
    parse(&text)
}

// ---------------------------------------------------------------------------------------------
// the leak checker (requirement F items 1-5; D and E structure)
// ---------------------------------------------------------------------------------------------

/// Checks a view against the oracle. `view` is the decoded JSON value of the view; `raw` the
/// encoded bytes it came from (JSON text or MessagePack). Returns the violations found.
pub fn check_view(o: &Oracle, view: &Value, raw: &[u8]) -> Vec<String> {
    let mut bad = Vec::new();

    // 1. Forbidden plain tokens anywhere in the encoded bytes and in every decoded string.
    let mut strings = Vec::new();
    all_strings(view, &mut strings);
    // A generic decode of the raw bytes (JSON or MessagePack) also yields every string.
    let generic: Option<Value> = serde_json::from_slice(raw)
        .ok()
        .or_else(|| rmp_serde::from_slice(raw).ok());
    let mut raw_strings = Vec::new();
    if let Some(g) = &generic {
        all_strings(g, &mut raw_strings);
    }
    for (t, id) in o.forbidden_strings() {
        if contains_bytes(raw, t.as_bytes()) || strings.iter().any(|s| s.contains(t.as_str())) {
            bad.push(format!("leak: token {t:?} of hidden object OBJ_{id}"));
        }
    }

    // 1b / 2. Id tokens: OBJ_<n> and CARD_<n> in every string.
    for s in strings.iter().chain(raw_strings.iter()) {
        for n in id_tokens(s, "OBJ_") {
            match o.by_id(n) {
                None => bad.push(format!(
                    "structure: OBJ_{n} is not an object of the omniscient state (slot ids must not \
                     look like ObjectIds)"
                )),
                Some(x) if !o.exposes_obj(x) => {
                    bad.push(format!("leak: OBJ_{n} of a hidden object ({:?})", x.place));
                }
                Some(_) => {}
            }
        }
        for n in id_tokens(s, "CARD_") {
            for x in o.objects.iter().filter(|x| x.card == n) {
                if !o.exposes_card(x) {
                    bad.push(format!("leak: CARD_{n} of a hidden object OBJ_{}", x.id));
                }
            }
        }
    }
    // Raw-text scan with a digit boundary (JSON text only; MessagePack is covered by the decode).
    if let Ok(text) = std::str::from_utf8(raw) {
        let objs: BTreeSet<u64> = id_tokens(text, "OBJ_").into_iter().collect();
        let cards: BTreeSet<u64> = id_tokens(text, "CARD_").into_iter().collect();
        for x in &o.objects {
            if !o.exposes_obj(x) && objs.contains(&x.id) {
                bad.push(format!("leak: OBJ_{} in the raw text", x.id));
            }
            if !o.exposes_card(x) && cards.contains(&x.card) {
                bad.push(format!("leak: CARD_{} in the raw text", x.card));
            }
        }
    }
    // Numeric ids under id-like keys.
    let mut ints = Vec::new();
    id_ints(view, &mut ints);
    if let Some(g) = &generic {
        id_ints(g, &mut ints);
    }
    for n in ints {
        for x in &o.objects {
            if (x.id == n && !o.exposes_obj(x)) || (x.card == n && !o.exposes_card(x)) {
                bad.push(format!(
                    "leak: integer id {n} of hidden object OBJ_{}",
                    x.id
                ));
            }
        }
    }

    // viewerId
    let want_viewer = o.viewer.map(|p| json!(format!("PLAYER_{p}")));
    if view.get("viewerId").is_none() {
        bad.push("schema: viewerId missing".to_string());
    } else if view["viewerId"] != want_viewer.clone().unwrap_or(Value::Null) {
        bad.push(format!(
            "viewerId {} != {:?}",
            view["viewerId"], want_viewer
        ));
    }

    // 3. Counts.
    let players = view["players"].as_array().cloned().unwrap_or_default();
    for (i, &p) in o.players.iter().enumerate() {
        let pk = format!("PLAYER_{p}");
        let entry = players.get(i);
        let hand = o.count(Place::Hand(p));
        let lib = o.count(Place::Library(p));
        match entry {
            Some(e) if e["playerId"] == json!(pk) => {
                if e["handCount"].as_u64() != Some(hand as u64) {
                    bad.push(format!(
                        "count: {pk} handCount {} != {hand}",
                        e["handCount"]
                    ));
                }
                if e["libraryCount"].as_u64() != Some(lib as u64) {
                    bad.push(format!(
                        "count: {pk} libraryCount {} != {lib}",
                        e["libraryCount"]
                    ));
                }
            }
            _ => bad.push(format!("players[{i}] is not {pk} (turn order)")),
        }
        for place in [Place::Hand(p), Place::Graveyard(p)] {
            let n = zone_array(view, place).map(Vec::len);
            if n != Some(o.count(place)) {
                bad.push(format!(
                    "count: {place:?} has {n:?} entries, truth {}",
                    o.count(place)
                ));
            }
        }
        let le = &view["zones"]["libraries"][pk.as_str()];
        if le["count"].as_u64() != Some(lib as u64) {
            bad.push(format!(
                "count: libraries.{pk}.count {} != {lib}",
                le["count"]
            ));
        }
    }
    for place in [
        Place::Battlefield,
        Place::Stack,
        Place::Exile,
        Place::Command,
    ] {
        let n = zone_array(view, place).map(Vec::len);
        if n != Some(o.count(place)) {
            bad.push(format!(
                "count: {place:?} has {n:?} entries, truth {}",
                o.count(place)
            ));
        }
    }

    // Hands (D).
    for &p in &o.players {
        let place = Place::Hand(p);
        let Some(entries) = zone_array(view, place) else {
            continue;
        };
        let truth = o.in_place(place);
        if o.viewer == Some(p) {
            let ids: BTreeSet<u64> = entries
                .iter()
                .filter_map(|e| entry_id(e).and_then(|s| parse_id(s, "OBJ_")))
                .collect();
            let want: BTreeSet<u64> = truth.iter().map(|x| x.id).collect();
            if ids != want {
                bad.push(format!("own hand ids {ids:?} != {want:?}"));
            }
            for e in entries {
                let id = entry_id(e).and_then(|s| parse_id(s, "OBJ_"));
                if let Some(x) = id.and_then(|n| o.by_id(n))
                    && e["cardDefId"].as_str() != Some(x.def_id.as_str())
                {
                    bad.push(format!("own hand OBJ_{} without its cardDefId", x.id));
                }
            }
        } else {
            let text = serde_json::to_string(entries).unwrap_or_default();
            if text.contains("OBJ_") {
                bad.push(format!(
                    "structure: an OBJ_ id in the opponent hand {place:?}"
                ));
            }
            let mut shown: Vec<String> = entries
                .iter()
                .filter_map(|e| e["cardDefId"].as_str().map(str::to_string))
                .collect();
            shown.sort();
            let mut want: Vec<String> = truth
                .iter()
                .filter(|x| x.identifiable)
                .map(|x| x.def_id.clone())
                .collect();
            want.sort();
            if shown != want {
                bad.push(format!(
                    "opponent hand {place:?}: identified {shown:?} != entitled {want:?}"
                ));
            }
            for e in entries {
                let identified = !e["cardDefId"].is_null();
                if e["hidden"].as_bool() != Some(!identified) {
                    bad.push(format!("opponent hand entry hidden flag wrong: {e}"));
                }
            }
        }
    }

    // Libraries (E).
    for &p in &o.players {
        let pk = format!("PLAYER_{p}");
        let le = &view["zones"]["libraries"][pk.as_str()];
        let truth = o.in_place(Place::Library(p));
        let kc = &le["knownContents"];
        let shown: Vec<String> = match kc {
            Value::Null => Vec::new(),
            Value::Array(a) => a
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| x.to_string())
                })
                .collect(),
            other => {
                bad.push(format!(
                    "libraries.{pk}.knownContents is not a list: {other}"
                ));
                Vec::new()
            }
        };
        let mut sorted = shown.clone();
        sorted.sort();
        if sorted != shown {
            bad.push(format!(
                "libraries.{pk}.knownContents not sorted (order leak): {shown:?}"
            ));
        }
        let mut entitled: BTreeMap<String, usize> = BTreeMap::new();
        for x in truth.iter().filter(|x| x.identifiable) {
            *entitled.entry(x.def_id.clone()).or_default() += 1;
        }
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for s in &shown {
            *seen.entry(s.clone()).or_default() += 1;
        }
        for (d, n) in &seen {
            if entitled.get(d).copied().unwrap_or(0) < *n {
                bad.push(format!(
                    "libraries.{pk}.knownContents shows {d} x{n} beyond the viewer's knowledge"
                ));
            }
        }
        let seen_set: BTreeSet<&String> = seen.keys().collect();
        let ent_set: BTreeSet<&String> = entitled.keys().collect();
        if seen_set != ent_set {
            bad.push(format!(
                "libraries.{pk}.knownContents set {seen_set:?} != entitled set {ent_set:?}"
            ));
        }
        let kp = &le["knownPositions"];
        if o.viewer == Some(p) {
            let keys: BTreeSet<usize> = kp
                .as_object()
                .map(|m| m.keys().filter_map(|k| k.parse().ok()).collect())
                .unwrap_or_default();
            let want: BTreeSet<usize> = o.positions.keys().copied().collect();
            if keys != want {
                bad.push(format!(
                    "libraries.{pk}.knownPositions keys {keys:?} != known {want:?}"
                ));
            }
            if let Some(m) = kp.as_object() {
                for (k, val) in m {
                    let Some(x) = k
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| o.positions.get(&i))
                        .and_then(|id| o.by_id(*id))
                    else {
                        continue;
                    };
                    let t = val.to_string();
                    if !(t.contains(&format!("\"OBJ_{}\"", x.id))
                        || t.contains(&format!("\"CARD_{}\"", x.card))
                        || t.contains(&format!("\"{}\"", x.def_id)))
                    {
                        bad.push(format!(
                            "libraries.{pk}.knownPositions[{k}] = {t} does not name the card there"
                        ));
                    }
                }
            } else if !is_empty_like(kp) {
                bad.push(format!("libraries.{pk}.knownPositions is not a map: {kp}"));
            }
            // OBJ_ ids of the own library only inside knownPositions.
            let mut rest = le.clone();
            if let Some(m) = rest.as_object_mut() {
                m.remove("knownPositions");
            }
            if rest.to_string().contains("OBJ_") {
                bad.push(format!(
                    "structure: OBJ_ id in libraries.{pk} outside knownPositions"
                ));
            }
        } else {
            if !is_empty_like(kp) {
                bad.push(format!(
                    "leak: knownPositions in libraries.{pk} of another player: {kp}"
                ));
            }
            if le.to_string().contains("OBJ_") {
                bad.push(format!("structure: OBJ_ id in libraries.{pk}"));
            }
        }
    }

    // Public zones (D): every object listed by its id; identity iff identifiable.
    for place in [
        Place::Battlefield,
        Place::Stack,
        Place::Exile,
        Place::Command,
    ]
    .into_iter()
    .chain(o.players.iter().map(|&p| Place::Graveyard(p)))
    {
        let Some(entries) = zone_array(view, place) else {
            bad.push(format!("schema: zone array {place:?} missing"));
            continue;
        };
        for x in o.in_place(place) {
            let want = format!("OBJ_{}", x.id);
            let Some(e) = entries.iter().find(|e| entry_id(e) == Some(want.as_str())) else {
                bad.push(format!("{place:?}: {want} not listed"));
                continue;
            };
            if x.identifiable {
                if e["cardDefId"].as_str() != Some(x.def_id.as_str()) {
                    bad.push(format!(
                        "{place:?}: {want} identifiable but cardDefId {}",
                        e["cardDefId"]
                    ));
                }
                if !hash_matches(&e["definitionHash"], &x.hash) {
                    bad.push(format!(
                        "{place:?}: {want} definitionHash {}",
                        e["definitionHash"]
                    ));
                }
                if e["cardId"] != json!(format!("CARD_{}", x.card)) {
                    bad.push(format!("{place:?}: {want} cardId {}", e["cardId"]));
                }
                if !x.face_down
                    && e["evaluatedCharacteristics"]["name"].as_str() != Some(x.name.as_str())
                {
                    bad.push(format!(
                        "{place:?}: {want} name {}",
                        e["evaluatedCharacteristics"]["name"]
                    ));
                }
            } else {
                for key in ["cardDefId", "cardId", "definitionHash", "supportStatus"] {
                    if !is_nullish(&e[key]) {
                        bad.push(format!(
                            "leak: {place:?} {want} unidentifiable but {key} = {}",
                            e[key]
                        ));
                    }
                }
            }
            if x.face_down && e["status"]["faceDown"] != json!(true) {
                bad.push(format!(
                    "{place:?}: {want} face down but status.faceDown {}",
                    e["status"]["faceDown"]
                ));
            }
        }
    }

    // 5. Spectator: nothing identified in any hand or library.
    if o.viewer.is_none() {
        for &p in &o.players {
            let pk = format!("PLAYER_{p}");
            if let Some(entries) = zone_array(view, Place::Hand(p)) {
                for e in entries {
                    if !e["cardDefId"].is_null() || e["hidden"] != json!(true) {
                        bad.push(format!("spectator: hand entry of {pk} identified: {e}"));
                    }
                }
            }
            let le = &view["zones"]["libraries"][pk.as_str()];
            if !is_empty_like(&le["knownContents"]) || !is_empty_like(&le["knownPositions"]) {
                bad.push(format!("spectator: library knowledge for {pk}: {le}"));
            }
        }
    }
    bad
}

/// Removes the per-viewer keys (`isActivatableNow`, `memory`) recursively.
pub fn strip_viewer_specific(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(k, _)| k.as_str() != "isActivatableNow" && k.as_str() != "memory")
                .map(|(k, x)| (k.clone(), strip_viewer_specific(x)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(strip_viewer_specific).collect()),
        other => other.clone(),
    }
}

/// F.6: the view and the omniscient state agree on every public field.
pub fn check_public_agreement(o: &Oracle, view: &Value, omni: &Value) -> Vec<String> {
    let mut bad = Vec::new();
    for key in [
        "matchId",
        "stateVersion",
        "stateHash",
        "rulesBaseline",
        "turnInfo",
    ] {
        if view[key] != omni[key] || view[key].is_null() && key != "turnInfo" {
            bad.push(format!(
                "public field {key}: view {} vs omniscient {}",
                view[key], omni[key]
            ));
        }
    }
    let vp = view["players"].as_array().cloned().unwrap_or_default();
    let op = omni["players"].as_array().cloned().unwrap_or_default();
    if vp.len() != op.len() {
        bad.push(format!("players length {} vs {}", vp.len(), op.len()));
    }
    for (a, b) in vp.iter().zip(op.iter()) {
        for key in [
            "playerId",
            "life",
            "counters",
            "handCount",
            "libraryCount",
            "inGame",
        ] {
            if a[key] != b[key] {
                bad.push(format!(
                    "players.{key}: view {} vs omniscient {}",
                    a[key], b[key]
                ));
            }
        }
    }
    let objects = omni_objects(omni);
    for x in o
        .objects
        .iter()
        .filter(|x| x.place.is_public() && !x.face_down)
    {
        let want = format!("OBJ_{}", x.id);
        let ve = zone_array(view, x.place)
            .and_then(|a| a.iter().find(|e| entry_id(e) == Some(want.as_str())));
        let oe = objects
            .iter()
            .find(|(_, _, e)| entry_id(e) == Some(want.as_str()));
        match (ve, oe) {
            (Some(ve), Some((_, _, oe))) => {
                if strip_viewer_specific(ve) != strip_viewer_specific(oe) {
                    bad.push(format!(
                        "public object {want}: view {ve} vs omniscient {oe}"
                    ));
                }
            }
            _ => bad.push(format!(
                "public object {want} missing in view or omniscient"
            )),
        }
    }
    bad
}

// ---------------------------------------------------------------------------------------------
// the omniscient state as an oracle (facade games)
// ---------------------------------------------------------------------------------------------

fn collect_objects(v: &Value, out: &mut Vec<Value>) {
    match v {
        Value::Array(a) => {
            for x in a {
                if x.get("objectId").is_some() {
                    out.push(x.clone());
                } else {
                    collect_objects(x, out);
                }
            }
        }
        Value::Object(m) => {
            if m.contains_key("objectId") {
                out.push(v.clone());
                return;
            }
            for x in m.values() {
                if x.is_array() || x.is_object() {
                    collect_objects(x, out);
                }
            }
        }
        _ => {}
    }
}

/// Every object entry of the omniscient state: (place, index in that zone, entry). The place
/// comes from the path `zones.<zone>[.PLAYER_<n>]`.
pub fn omni_objects(omni: &Value) -> Vec<(Place, usize, Value)> {
    let mut out = Vec::new();
    let z = &omni["zones"];
    for (key, place) in [
        ("battlefield", Place::Battlefield),
        ("stack", Place::Stack),
        ("exile", Place::Exile),
        ("command", Place::Command),
    ] {
        let mut v = Vec::new();
        collect_objects(&z[key], &mut v);
        out.extend(v.into_iter().enumerate().map(|(i, e)| (place, i, e)));
    }
    for key in ["hands", "libraries", "graveyards"] {
        if let Some(m) = z[key].as_object() {
            for (pk, val) in m {
                let Some(p) = parse_id(pk, "PLAYER_") else {
                    continue;
                };
                let place = match key {
                    "hands" => Place::Hand(p),
                    "libraries" => Place::Library(p),
                    _ => Place::Graveyard(p),
                };
                let mut v = Vec::new();
                collect_objects(val, &mut v);
                out.extend(v.into_iter().enumerate().map(|(i, e)| (place, i, e)));
            }
        }
    }
    out
}

/// The players of the omniscient state, in its `players` order.
pub fn omni_players(omni: &Value) -> Vec<u64> {
    omni["players"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| p["playerId"].as_str().and_then(|s| parse_id(s, "PLAYER_")))
                .collect()
        })
        .unwrap_or_default()
}

/// The synthetic decks have no reveal or look effects. During mulligans the owner knows
/// previously seen cards as a set, and knows the positions of cards put on the bottom.
/// Use stable card identities across moves, because a new object id is allocated on entry.
#[derive(Default)]
pub struct FacadeKnowledge {
    seen: BTreeSet<(u64, u64)>,
    bottom: BTreeSet<(u64, u64)>,
    forced: BTreeMap<u64, usize>,
}

impl FacadeKnowledge {
    /// Snapshot the chooser's hand before submitting, including when a declaration will
    /// resolve only after the other player answers. Never consult player views.
    pub fn hand(
        e: &dyn IRulesEngine,
        s: MatchSessionId,
        req: &PendingChoiceRequest,
    ) -> BTreeMap<u64, u64> {
        if !matches!(req.payload, ChoicePayload::MulliganDecision { .. }) {
            return BTreeMap::new();
        }
        let omni = omni_json(&e.get_omniscient_state(s).expect("omniscient"));
        omni_objects(&omni)
            .into_iter()
            .filter(|(place, _, _)| *place == Place::Hand(req.chooser.get()))
            .map(|(_, _, entry)| {
                let id = parse_id(entry_id(&entry).expect("object"), "OBJ_").expect("object id");
                let card =
                    parse_id(entry["cardId"].as_str().expect("card"), "CARD_").expect("card id");
                (id, card)
            })
            .collect()
    }

    pub fn accepted(
        &mut self,
        req: &PendingChoiceRequest,
        hand: &BTreeMap<u64, u64>,
        answer: &ChoiceResponse,
    ) {
        let ChoicePayload::MulliganDecision { to_bottom, .. } = &req.payload else {
            return;
        };
        let p = req.chooser.get();
        self.seen.extend(hand.values().map(|&card| (p, card)));
        match answer {
            ChoiceResponse::KeepHand { bottom } => {
                self.bottom
                    .extend(bottom.iter().map(|id| (p, hand[&id.get()])));
            }
            ChoiceResponse::TakeMulligan => {
                // A shuffle retains set knowledge only (SRS 2.4). The last possible
                // mulligan forces the entire new hand to the bottom (FP-046).
                self.bottom.retain(|&(owner, _)| owner != p);
                if usize::try_from(*to_bottom).expect("small hand") + 1 == hand.len() {
                    self.forced.insert(p, hand.len());
                }
            }
            _ => panic!("unexpected mulligan answer"),
        }
    }

    fn project(&mut self, o: &mut Oracle) {
        let Some(p) = o.viewer else { return };
        if o.count(Place::Hand(p)) == 0
            && let Some(n) = self.forced.remove(&p)
        {
            for x in o.in_place(Place::Library(p)).iter().rev().take(n) {
                self.bottom.insert((p, x.card));
            }
        }
        for x in &mut o.objects {
            if x.place == Place::Library(p) {
                let key = (p, x.card);
                if self.bottom.contains(&key) {
                    o.positions.insert(x.index, x.id);
                    x.identifiable = true;
                } else if self.seen.contains(&key) {
                    x.identifiable = true;
                }
            }
        }
    }
}

/// Implicit entitlements from the omniscient state. The facade history adds explicit
/// knowledge before checking a game in progress.
pub fn oracle_from_omni(omni: &Value, viewer: Viewer, defs: &[CardDefinitionDSL]) -> Oracle {
    let vp = match viewer {
        Viewer::Player(p) => Some(p.get()),
        Viewer::Spectator => None,
    };
    let objects = omni_objects(omni)
        .into_iter()
        .map(|(place, index, e)| {
            let def_id = e["cardDefId"]
                .as_str()
                .expect("omniscient cardDefId")
                .to_string();
            let d = defs
                .iter()
                .find(|d| d.card_def_id == def_id)
                .expect("omniscient cardDefId is a registered definition");
            let face_down = e["status"]["faceDown"].as_bool().unwrap_or(false)
                || e["faceDown"].as_bool().unwrap_or(false);
            let owner = e["ownerId"]
                .as_str()
                .and_then(|s| parse_id(s, "PLAYER_"))
                .unwrap_or(0);
            let identifiable = (place.is_public() && !face_down)
                || (vp.is_some() && place == Place::Hand(vp.unwrap_or(0)));
            OObj {
                id: entry_id(&e)
                    .and_then(|s| parse_id(s, "OBJ_"))
                    .expect("omniscient objectId is OBJ_<n>"),
                card: e["cardId"]
                    .as_str()
                    .and_then(|s| parse_id(s, "CARD_"))
                    .expect("omniscient cardId is CARD_<n>"),
                def_id,
                name: d.faces[0].name.clone(),
                hash: d.definition_hash.clone(),
                place,
                index,
                owner,
                face_down,
                identifiable,
                memo: None,
            }
        })
        .collect();
    Oracle {
        viewer: vp,
        players: omni_players(omni),
        objects,
        positions: BTreeMap::new(),
    }
}

/// Runs the full checker on a view in both encodings and against the omniscient state; returns
/// the violations, each prefixed by the encoding.
pub fn check_all(o: &Oracle, v: &RedactedGameStateView, omni: &Value) -> Vec<String> {
    let (jv, text, mp, mv) = encodings(v);
    let mut bad: Vec<String> = check_view(o, &jv, text.as_bytes())
        .into_iter()
        .map(|s| format!("[json] {s}"))
        .collect();
    bad.extend(
        check_view(o, &mv, &mp)
            .into_iter()
            .map(|s| format!("[msgpack] {s}")),
    );
    if jv != mv {
        bad.push("JSON and MessagePack encodings decode to different views".to_string());
    }
    bad.extend(
        check_public_agreement(o, &jv, omni)
            .into_iter()
            .map(|s| format!("[public] {s}")),
    );
    bad
}

// ---------------------------------------------------------------------------------------------
// mutation helpers (the checker must not be vacuous)
// ---------------------------------------------------------------------------------------------

/// A hidden object of the oracle whose cardDefId is not visible through any identifiable
/// object, if any.
pub fn leakable(o: &Oracle) -> Option<OObj> {
    let allowed = o.allowed_strings();
    o.objects
        .iter()
        .find(|x| !x.identifiable && !x.place.is_public() && !allowed.contains(&x.def_id))
        .cloned()
}

/// A hidden-zone object whose `OBJ_<n>` the viewer may not see, if any.
pub fn hidden_obj(o: &Oracle) -> Option<OObj> {
    o.objects.iter().find(|x| !o.exposes_obj(x)).cloned()
}

/// Injects `value` under a new key into the first entry of an opponent hand, or of the
/// battlefield, or at the root.
pub fn inject(view: &Value, o: &Oracle, key: &str, value: Value) -> Value {
    let mut m = view.clone();
    for &p in &o.players {
        if Some(p) == o.viewer {
            continue;
        }
        let pk = format!("PLAYER_{p}");
        if let Some(Value::Object(e)) = m["zones"]["hands"][pk.as_str()].get_mut(0) {
            e.insert(key.to_string(), value);
            return m;
        }
    }
    if let Some(r) = m.as_object_mut() {
        r.insert(key.to_string(), value);
    }
    m
}

/// Asserts the checker flags a view with `value` injected, in JSON text and in MessagePack
/// bytes (named-map encoding of the mutated tree).
pub fn assert_detected(o: &Oracle, view: &Value, key: &str, value: Value) {
    let m = inject(view, o, key, value.clone());
    let text = serde_json::to_string(&m).expect("json");
    let jbad = check_view(o, &m, text.as_bytes());
    assert!(
        !jbad.is_empty(),
        "mutation check: injecting {key}={value} into the JSON view must be detected"
    );
    let mp = rmp_serde::to_vec_named(&m).expect("msgpack");
    // The decoded tree is the unmutated view: only the raw MessagePack bytes carry the leak.
    let mbad = check_view(o, view, &mp);
    assert!(
        !mbad.is_empty(),
        "mutation check: injecting {key}={value} into the MessagePack bytes must be detected"
    );
}

// ---------------------------------------------------------------------------------------------
// facade games
// ---------------------------------------------------------------------------------------------

/// The tiny two-player format: the `core-duel` preset with starting hand 3, 6-8 card decks, no
/// ban list, the given timeout policy.
pub fn tiny_format(policy: TimeoutPolicy) -> FormatConfig {
    let mut f = preset("core-duel").expect("core-duel preset");
    f.format_id = "test.tiny".to_string();
    f.starting_hand_size = 3;
    f.deck.min_main = 6;
    f.deck.max_main = Some(8);
    f.deck.max_sideboard = 0;
    f.banlist_ref = None;
    f.timeout_policy = policy;
    f.check().expect("tiny format is valid");
    f
}

pub fn deck(list: &[(String, u32)]) -> DeckSubmission {
    DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: list
            .iter()
            .map(|(id, n)| DeckEntry {
                card_def_id: id.clone(),
                count: *n,
            })
            .collect(),
        sideboard: Vec::new(),
    }
}

/// A fixed two-seat config: seat 1 plays definitions 1-3 (2 each), seat 2 definitions 7-9.
pub fn fixed_config(policy: TimeoutPolicy) -> MatchConfig {
    let d0: Vec<(String, u32)> = (1..=3).map(|i| (def_id(i), 2)).collect();
    let d1: Vec<(String, u32)> = (7..=9).map(|i| (def_id(i), 2)).collect();
    MatchConfig {
        format: tiny_format(policy),
        decks: vec![deck(&d0), deck(&d1)],
        starting_player: None,
    }
}

/// A random deck of 6-8 cards for `seat` (0 or 1): mostly definitions of the seat's half of the
/// catalog, at most 4 copies each.
pub fn random_deck(g: &mut Gen, seat: usize) -> DeckSubmission {
    let size = g.range(6, 8);
    let mut counts: BTreeMap<usize, u32> = BTreeMap::new();
    let mut n = 0;
    while n < size {
        let d = if g.chance(1, 10) {
            g.range(1, N_DEFS)
        } else {
            seat * 6 + g.range(1, 6)
        };
        let c = counts.entry(d).or_default();
        if *c < 4 {
            *c += 1;
            n += 1;
        }
    }
    let list: Vec<(String, u32)> = counts.into_iter().map(|(d, c)| (def_id(d), c)).collect();
    deck(&list)
}

/// A fresh engine with the synthetic catalog registered.
pub fn view_engine() -> Box<dyn IRulesEngine> {
    let mut e: Box<dyn IRulesEngine> = Box::new(RulesEngine::new());
    let report = e.register_card_definitions(catalog());
    assert!(
        report.rejected.is_empty(),
        "the synthetic catalog registers"
    );
    e
}

pub fn pending(e: &dyn IRulesEngine, s: MatchSessionId) -> Option<PendingChoiceRequest> {
    e.get_pending_choice(s).expect("get_pending_choice")
}

/// A legal-looking answer drawn from the request's own options: one of the listed priority
/// actions or a pass; keep (bottoming the first cards) or take a mulligan; otherwise the
/// request's default.
pub fn random_answer(g: &mut Gen, req: &PendingChoiceRequest) -> ChoiceResponse {
    match &req.payload {
        ChoicePayload::PriorityAction {
            actions, can_pass, ..
        } => {
            if !actions.is_empty() && (g.chance(1, 3) || !*can_pass) {
                actions[g.below(actions.len())].clone()
            } else if *can_pass {
                ChoiceResponse::PassPriority
            } else {
                req.default_on_timeout.clone()
            }
        }
        ChoicePayload::MulliganDecision {
            hand, to_bottom, ..
        } => {
            if g.chance(1, 4) && req.validate(&ChoiceResponse::TakeMulligan).is_ok() {
                return ChoiceResponse::TakeMulligan;
            }
            let n = usize::try_from(*to_bottom).unwrap_or(usize::MAX);
            let keep = ChoiceResponse::KeepHand {
                bottom: hand.iter().take(n).copied().collect(),
            };
            if req.validate(&keep).is_ok() {
                keep
            } else {
                req.default_on_timeout.clone()
            }
        }
        _ => req.default_on_timeout.clone(),
    }
}

/// The safe answer: pass, keep, or the default.
pub fn safe_answer(req: &PendingChoiceRequest) -> ChoiceResponse {
    match &req.payload {
        ChoicePayload::PriorityAction { can_pass: true, .. } => ChoiceResponse::PassPriority,
        ChoicePayload::MulliganDecision {
            hand, to_bottom, ..
        } => {
            let n = usize::try_from(*to_bottom).unwrap_or(usize::MAX);
            let keep = ChoiceResponse::KeepHand {
                bottom: hand.iter().take(n).copied().collect(),
            };
            if req.validate(&keep).is_ok() {
                keep
            } else {
                req.default_on_timeout.clone()
            }
        }
        _ => req.default_on_timeout.clone(),
    }
}

pub fn respond(
    e: &mut dyn IRulesEngine,
    s: MatchSessionId,
    player: PlayerId,
    request_id: RequestId,
    response: ChoiceResponse,
) -> Result<StepResult, ApiError> {
    e.submit_action(
        s,
        player,
        PlayerAction::Respond {
            request_id,
            response,
        },
    )
}

/// One accepted answer of a log.
#[derive(Clone, Debug)]
pub struct Answer {
    pub player: PlayerId,
    pub request_id: RequestId,
    pub response: ChoiceResponse,
}

/// The `stateVersion` of a facade view.
pub fn version_of(e: &dyn IRulesEngine, s: MatchSessionId) -> u64 {
    let v = e
        .get_player_view(s, Viewer::Spectator)
        .expect("spectator view");
    parse(&v.to_json().expect("to_json"))["stateVersion"]
        .as_u64()
        .expect("stateVersion is an unsigned integer")
}

/// The `stateHash` of a facade view.
pub fn hash_of(e: &dyn IRulesEngine, s: MatchSessionId) -> String {
    let v = e
        .get_player_view(s, Viewer::Spectator)
        .expect("spectator view");
    parse(&v.to_json().expect("to_json"))["stateHash"]
        .as_str()
        .expect("stateHash is a string")
        .to_string()
}

/// Answers the pending request with a random answer from its options; a refusal (for example
/// `unsupported by the engine host:`) must leave `stateVersion` unchanged and is followed by the
/// safe answer. Returns the accepted answer's result, or `None` when nothing is pending.
pub fn random_step(
    e: &mut dyn IRulesEngine,
    s: MatchSessionId,
    g: &mut Gen,
    log: &mut Vec<Answer>,
) -> Option<StepResult> {
    let req = pending(e, s)?;
    let before = version_of(e, s);
    let first = random_answer(g, &req);
    let r = match respond(e, s, req.chooser, req.request_id, first.clone()) {
        Ok(r) => {
            log.push(Answer {
                player: req.chooser,
                request_id: req.request_id,
                response: first,
            });
            r
        }
        Err(_) => {
            assert_eq!(
                version_of(e, s),
                before,
                "REQ-NET-001: a refused answer does not change stateVersion"
            );
            let safe = safe_answer(&req);
            let r = respond(e, s, req.chooser, req.request_id, safe.clone())
                .expect("the safe answer is accepted");
            log.push(Answer {
                player: req.chooser,
                request_id: req.request_id,
                response: safe,
            });
            r
        }
    };
    assert_eq!(
        version_of(e, s),
        before + 1,
        "REQ-NET-001: stateVersion increases by one per accepted answer"
    );
    Some(r)
}

/// Replays a log of accepted answers on a session.
pub fn replay(e: &mut dyn IRulesEngine, s: MatchSessionId, log: &[Answer]) {
    for a in log {
        respond(e, s, a.player, a.request_id, a.response.clone()).expect("replayed answer");
    }
}

/// The players of a facade match, from its omniscient state.
pub fn facade_players(e: &dyn IRulesEngine, s: MatchSessionId) -> Vec<PlayerId> {
    let o = e.get_omniscient_state(s).expect("omniscient");
    omni_players(&parse(&o.to_json().expect("to_json")))
        .into_iter()
        .map(PlayerId::new)
        .collect()
}

/// Checks every viewer's facade view at this moment; panics with the violations.
pub fn check_facade(
    e: &dyn IRulesEngine,
    s: MatchSessionId,
    defs: &[CardDefinitionDSL],
    knowledge: &mut FacadeKnowledge,
    ctx: &str,
) {
    let omni = e.get_omniscient_state(s).expect("get_omniscient_state");
    let oj = omni_json(&omni);
    let players = omni_players(&oj);
    assert_eq!(
        players.len(),
        2,
        "{ctx}: two players in the omniscient state"
    );
    let total: u64 = oj["players"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|p| {
                    p["handCount"].as_u64().unwrap_or(0) + p["libraryCount"].as_u64().unwrap_or(0)
                })
                .sum()
        })
        .unwrap_or(0);
    let hidden_listed = omni_objects(&oj)
        .iter()
        .filter(|(p, _, _)| !p.is_public())
        .count() as u64;
    assert_eq!(
        hidden_listed, total,
        "{ctx}: the omniscient state lists every hand and library object"
    );
    let mut viewers: Vec<Viewer> = players
        .iter()
        .map(|&p| Viewer::Player(PlayerId::new(p)))
        .collect();
    viewers.push(Viewer::Spectator);
    for v in viewers {
        let view = e.get_player_view(s, v).expect("get_player_view");
        let mut o = oracle_from_omni(&oj, v, defs);
        knowledge.project(&mut o);
        let bad = check_all(&o, &view, &oj);
        assert!(bad.is_empty(), "{ctx} viewer {v:?}: {bad:#?}");
    }
}
