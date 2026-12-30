// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the views and their wire schema (REQ-NET-001, REQ-NET-002, REQ-CORE-004).
//! Synthetic cards only (R5).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId};
use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST, Layer};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use serde_json::Value;

use super::*;
use crate::events::{EventState, Phase, Step};
use crate::format::{RULES_BASELINE, preset};
use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
use crate::memory::{ChoiceValue, MemoryTable};
use crate::permanent::{AttachTarget, AttackState, AttackTarget, Permanents};
use crate::state::{DesignationValue, GameState};
use crate::zones::{MoveRequest, Position, ZoneKind, Zones, ZonesConfig};

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);

const GREEN: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");
const RED: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_red_3_1.json");
const BLUE: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_blue_1_3.json");
const WHITE: &[u8] =
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_white_1_1.json");
const HASTE: &[u8] = include_bytes!("../../../../tests/fixtures/cards/keywords/haste_2_1.json");
const LAND: &[u8] = include_bytes!("../../../../tests/fixtures/cards/lands/mana_land_green.json");

fn def(bytes: &[u8]) -> CardDefinitionDSL {
    CardDefinitionDSL::from_json(bytes).expect("fixture loads")
}

/// A hand-built world: every component a view reads, and the ids of interesting objects.
struct Fixture {
    game: GameState,
    zones: Zones,
    ids: IdGenerator<ObjectId>,
    permanents: Permanents,
    memories: MemoryTable,
    knowledge: Knowledge,
    defs: BTreeMap<CardId, CardDefinitionDSL>,
    events: EventState,
    /// P1's hand (GREEN x2).
    p1_hand: Vec<ObjectId>,
    /// P2's hand (RED x3).
    p2_hand: Vec<ObjectId>,
    /// P1's library, top first (BLUE x3).
    p1_library: Vec<ObjectId>,
    /// P2's library, top first (WHITE x4).
    p2_library: Vec<ObjectId>,
    /// A face-up P1 creature on the battlefield (GREEN).
    p1_creature: ObjectId,
    /// A face-down P2 permanent on the battlefield (HASTE card).
    p2_face_down: ObjectId,
    /// A P2 land on the battlefield.
    p2_land: ObjectId,
    /// A face-down card exiled by P2 (HASTE card).
    p2_exiled: ObjectId,
}

impl Fixture {
    fn add(&mut self, bytes: &[u8], owner: PlayerId, req: MoveRequest) -> ObjectId {
        let card = self.game.issue_card_id().expect("card id");
        self.defs.insert(card, def(bytes));
        self.zones
            .create_object(&mut self.ids, card, owner, req)
            .expect("object")
    }

    fn to(kind: ZoneKind) -> MoveRequest {
        MoveRequest {
            position: Position::Bottom,
            ..MoveRequest::new(kind)
        }
    }

    fn new() -> Fixture {
        let game = GameState::new(7, 2, 20).expect("game");
        let zones = Zones::new(&[P1, P2], ZonesConfig::default());
        let mut f = Fixture {
            game,
            zones,
            ids: IdGenerator::new(),
            permanents: Permanents::new(),
            memories: MemoryTable::new(),
            knowledge: Knowledge::new(),
            defs: BTreeMap::new(),
            events: EventState::new(),
            p1_hand: Vec::new(),
            p2_hand: Vec::new(),
            p1_library: Vec::new(),
            p2_library: Vec::new(),
            p1_creature: ObjectId::new(0),
            p2_face_down: ObjectId::new(0),
            p2_land: ObjectId::new(0),
            p2_exiled: ObjectId::new(0),
        };
        for _ in 0..2 {
            let id = f.add(GREEN, P1, Self::to(ZoneKind::Hand));
            f.p1_hand.push(id);
        }
        for _ in 0..3 {
            let id = f.add(RED, P2, Self::to(ZoneKind::Hand));
            f.p2_hand.push(id);
        }
        for _ in 0..3 {
            let id = f.add(BLUE, P1, Self::to(ZoneKind::Library));
            f.p1_library.push(id);
        }
        for _ in 0..4 {
            let id = f.add(WHITE, P2, Self::to(ZoneKind::Library));
            f.p2_library.push(id);
        }
        f.p1_creature = f.add(GREEN, P1, Self::to(ZoneKind::Battlefield));
        f.permanents.enter(f.p1_creature, P1, 0).expect("enters");
        f.p2_face_down = f.add(
            HASTE,
            P2,
            MoveRequest {
                face_down: true,
                ..Self::to(ZoneKind::Battlefield)
            },
        );
        f.permanents.enter(f.p2_face_down, P2, 0).expect("enters");
        f.permanents
            .set_face_down(f.p2_face_down, true)
            .expect("face down");
        f.p2_land = f.add(LAND, P2, Self::to(ZoneKind::Battlefield));
        f.permanents.enter(f.p2_land, P2, 0).expect("enters");
        f.add(GREEN, P1, Self::to(ZoneKind::Graveyard));
        f.p2_exiled = f.add(
            HASTE,
            P2,
            MoveRequest {
                face_down: true,
                ..Self::to(ZoneKind::Exile)
            },
        );
        f
    }

    fn src(&self) -> ViewSource<'_> {
        ViewSource::new(
            &self.game,
            &self.zones,
            &self.permanents,
            &self.memories,
            &self.knowledge,
            &self.defs,
        )
        .with_events(&self.events)
    }

    fn view(&self, viewer: Viewer) -> RedactedGameStateView {
        project_view(&self.src(), viewer).expect("view")
    }

    fn json(&self, viewer: Viewer) -> String {
        self.view(viewer).to_json().expect("json")
    }

    fn card_of(&self, id: ObjectId) -> CardId {
        self.zones.object(id).expect("object").card
    }
}

/// The battlefield entry of `id` in `v`.
fn on_field(v: &RedactedGameStateView, id: ObjectId) -> ObjectEntryView {
    v.zones
        .battlefield
        .iter()
        .find(|o| o.object_id == object_wire(id))
        .cloned()
        .expect("listed")
}

/// Whether `text` contains the JSON string `"s"`.
fn has_str(text: &str, s: &str) -> bool {
    text.contains(&format!("\"{s}\""))
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().expect("object").keys().cloned().collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

/// Asserts no JSON number in `v` is a float (R3).
fn no_floats(v: &Value) {
    match v {
        Value::Number(n) => assert!(n.is_i64() || n.is_u64(), "{n}"),
        Value::Array(a) => a.iter().for_each(no_floats),
        Value::Object(o) => o.values().for_each(no_floats),
        _ => {}
    }
}

const VIEWERS: [Viewer; 3] = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator];

// -------------------------------------------------------------------------------------------
// Schema (REQ-NET-001, REQ-NET-002)
// -------------------------------------------------------------------------------------------

/// REQ-NET-002, REQ-NET-001: the root, turnInfo, player, zones and object members are exactly
/// the SRS 15.2 schema's, with the expected values.
#[test]
fn req_net_002_schema_members_present() {
    let f = Fixture::new();
    let v: Value = serde_json::from_str(&f.json(Viewer::Player(P1))).expect("json");
    assert_eq!(
        keys(&v),
        set(&[
            "matchId",
            "stateVersion",
            "stateHash",
            "rulesBaseline",
            "sandboxed",
            "viewerId",
            "turnInfo",
            "players",
            "zones"
        ])
    );
    assert_eq!(
        keys(&v["turnInfo"]),
        set(&[
            "turnNumber",
            "activePlayerId",
            "priorityPlayerId",
            "phase",
            "step",
            "dayNight",
            "monarch",
            "initiative"
        ])
    );
    assert_eq!(
        keys(&v["players"][0]),
        set(&[
            "playerId",
            "life",
            "inGame",
            "manaPool",
            "counters",
            "designations",
            "landsPlayedThisTurn",
            "landPlaysAllowed",
            "maxHandSize",
            "handCount",
            "libraryCount",
            "leaderDamageTaken"
        ])
    );
    assert_eq!(
        keys(&v["players"][0]["designations"]),
        set(&["speed", "citysBlessing", "ringTemptCount"])
    );
    assert_eq!(
        keys(&v["zones"]),
        set(&[
            "battlefield",
            "stack",
            "hands",
            "libraries",
            "graveyards",
            "exile",
            "command"
        ])
    );
    let creature = &v["zones"]["battlefield"][0];
    assert_eq!(
        keys(creature),
        set(&[
            "objectId",
            "cardId",
            "cardDefId",
            "definitionHash",
            "supportStatus",
            "ownerId",
            "controllerId",
            "evaluatedCharacteristics",
            "status",
            "summoningSick",
            "designations",
            "memory",
            "counters",
            "markedDamage",
            "combatState",
            "attachedTo",
            "attachments"
        ])
    );
    assert_eq!(
        keys(&creature["evaluatedCharacteristics"]),
        set(&[
            "name",
            "manaCost",
            "manaValue",
            "colors",
            "cardTypes",
            "subtypes",
            "power",
            "toughness",
            "basePower",
            "baseToughness",
            "abilities"
        ])
    );
    assert_eq!(
        keys(&creature["status"]),
        set(&["tapped", "flipped", "faceDown", "phasedOut"])
    );
    assert_eq!(
        keys(&creature["combatState"]),
        set(&["attacking", "blocking", "blocked"])
    );
    assert_eq!(v["matchId"], "match-0");
    assert_eq!(v["stateVersion"], 0);
    assert_eq!(v["rulesBaseline"], RULES_BASELINE);
    assert_eq!(v["sandboxed"], false);
    assert_eq!(v["viewerId"], "PLAYER_1");
    assert_eq!(v["turnInfo"]["dayNight"], Value::Null);
    assert_eq!(v["players"][0]["playerId"], "PLAYER_1");
    assert_eq!(v["players"][0]["life"], 20);
    assert_eq!(v["players"][0]["inGame"], true);
    assert_eq!(v["players"][0]["handCount"], 2);
    assert_eq!(v["players"][0]["libraryCount"], 3);
    assert_eq!(v["players"][0]["maxHandSize"], 7);
    assert_eq!(v["players"][0]["landPlaysAllowed"], 1);
    assert_eq!(v["players"][0]["landsPlayedThisTurn"], Value::Null);
    assert_eq!(creature["objectId"], object_wire(f.p1_creature));
    assert_eq!(creature["cardId"], card_wire(f.card_of(f.p1_creature)));
    assert_eq!(creature["cardDefId"], "test.vanilla_green_2_2");
    assert_eq!(creature["supportStatus"], "AUTO_PARSED");
    let hash = creature["definitionHash"].as_str().expect("hash");
    assert!(
        hash.starts_with("sha256:") && hash.len() == 7 + 64,
        "{hash}"
    );
    let ec = &creature["evaluatedCharacteristics"];
    assert_eq!(ec["name"], "test.vanilla_green_2_2");
    assert_eq!(ec["manaCost"], "{1}{G}");
    assert_eq!(ec["manaValue"], 2);
    assert_eq!(ec["colors"], serde_json::json!(["G"]));
    assert_eq!(ec["cardTypes"], serde_json::json!(["CREATURE"]));
    assert_eq!(ec["power"], 2);
    assert_eq!(ec["toughness"], 2);
    assert_eq!(ec["basePower"], 2);
    assert_eq!(ec["baseToughness"], 2);
    assert_eq!(creature["summoningSick"], true);
    no_floats(&v);
}

/// REQ-NET-001: stateHash is `0x` + the game state hash and equal for every viewer and the
/// omniscient state; matchId and stateVersion come from the source; the hash changes with
/// the game state.
#[test]
fn req_net_001_hash_and_version_equal_for_every_viewer() {
    let f = Fixture::new();
    let src = f.src().with_state_version(42).with_match_id("match-9");
    let expected = format!("0x{}", f.game.state_hash().to_hex());
    let omni = omniscient_state(&src).expect("omniscient");
    assert_eq!(omni.state_hash, expected);
    assert_eq!(omni.state_version, 42);
    assert_eq!(omni.match_id, "match-9");
    for viewer in VIEWERS {
        let v = project_view(&src, viewer).expect("view");
        assert_eq!(v.state_hash, expected);
        assert_eq!(v.state_version, 42);
        assert_eq!(v.match_id, "match-9");
        assert_eq!(v.turn_info, omni.turn_info);
        assert_eq!(v.players, omni.players);
    }
    let mut g = f.game.clone();
    g.player_mut(P1).expect("p1").set_life(3);
    let src2 = ViewSource::new(
        &g,
        &f.zones,
        &f.permanents,
        &f.memories,
        &f.knowledge,
        &f.defs,
    );
    let changed = project_view(&src2, Viewer::Spectator).expect("view");
    assert_ne!(changed.state_hash, expected);
    assert_eq!(changed.players[0].life, 3);
}

/// REQ-NET-002: JSON and MessagePack round trips are equal to the value, and repeated
/// encodings are byte-identical (R3), for every viewer and the omniscient state.
#[test]
fn req_net_002_round_trips_and_byte_stable() {
    let f = Fixture::new();
    for viewer in VIEWERS {
        let v = f.view(viewer);
        let json = v.to_json().expect("json");
        let mp = v.to_msgpack().expect("msgpack");
        assert_eq!(RedactedGameStateView::from_json(&json).expect("decodes"), v);
        assert_eq!(
            RedactedGameStateView::from_msgpack(&mp).expect("decodes"),
            v
        );
        assert_eq!(f.view(viewer).to_json().expect("json"), json);
        assert_eq!(f.view(viewer).to_msgpack().expect("msgpack"), mp);
        no_floats(&serde_json::from_str(&json).expect("json"));
    }
    let o = omniscient_state(&f.src()).expect("omniscient");
    let json = o.to_json().expect("json");
    let mp = o.to_msgpack().expect("msgpack");
    assert_eq!(OmniscientGameState::from_json(&json).expect("decodes"), o);
    assert_eq!(OmniscientGameState::from_msgpack(&mp).expect("decodes"), o);
    let again = omniscient_state(&f.src()).expect("o");
    assert_eq!(again.to_json().expect("json"), json);
    assert_eq!(again.to_msgpack().expect("mp"), mp);
}

/// REQ-NET-002: the format's rules baseline and the sandbox flag are reported; the source's
/// Debug output shows no component.
#[test]
fn req_net_002_format_and_sandbox_settings() {
    let f = Fixture::new();
    let mut format = preset("open-duel").expect("preset");
    format.rules_baseline = "CR-TEST".to_owned();
    let v = project_view(
        &f.src().with_format(&format).with_sandboxed(true),
        Viewer::Spectator,
    )
    .expect("view");
    assert_eq!(v.rules_baseline, "CR-TEST");
    assert!(v.sandboxed);
    let debug = format!("{:?}", f.src());
    assert!(debug.contains("match-0") && !debug.contains("vanilla"));
}

// -------------------------------------------------------------------------------------------
// Redaction (REQ-CORE-004, REQ-NET-002)
// -------------------------------------------------------------------------------------------

/// REQ-CORE-004, REQ-NET-002: the own hand is full; the opponent's hand and every library show
/// no object id, card id or definition, only counts and opaque slots.
#[test]
fn req_core_004_hands_and_libraries_redacted() {
    let f = Fixture::new();
    let v = f.view(Viewer::Player(P1));
    let json = v.to_json().expect("json");
    let own = &v.zones.hands["PLAYER_1"];
    assert_eq!(own.len(), 2);
    for (entry, id) in own.iter().zip(&f.p1_hand) {
        let HandEntryView::Visible(o) = entry else {
            panic!("own hand entry is hidden");
        };
        assert_eq!(o.object_id, object_wire(*id));
        assert_eq!(o.card_def_id.as_deref(), Some("test.vanilla_green_2_2"));
        assert!(o.evaluated_characteristics.is_some());
    }
    let opp = &v.zones.hands["PLAYER_2"];
    assert_eq!(opp.len(), 3);
    for (i, entry) in opp.iter().enumerate() {
        assert_eq!(
            entry,
            &HandEntryView::Hidden(HiddenCardView {
                slot_id: hand_slot_wire(P2, i),
                hidden: true,
                card_def_id: None,
                known_because: None,
            })
        );
    }
    for id in f.p2_hand.iter().chain(&f.p2_library).chain(&f.p1_library) {
        assert!(!has_str(&json, &object_wire(*id)), "object id leaked");
        assert!(
            !has_str(&json, &card_wire(f.card_of(*id))),
            "card id leaked"
        );
    }
    assert!(!json.contains("test.vanilla_red_3_1"));
    assert!(!json.contains("test.vanilla_white_1_1"));
    assert!(!json.contains("test.vanilla_blue_1_3"));
    assert_eq!(
        v.zones.libraries["PLAYER_2"],
        LibraryView {
            count: 4,
            known_contents: Vec::new(),
            known_positions: None,
        }
    );
    assert_eq!(
        v.zones.libraries["PLAYER_1"],
        LibraryView {
            count: 3,
            known_contents: Vec::new(),
            known_positions: Some(BTreeMap::new()),
        }
    );
    assert_eq!(v.players[1].hand_count, 3);
    assert_eq!(v.players[1].library_count, 4);
}

/// REQ-CORE-004: a revealed opponent hand card is shown (by cardDefId only, in an opaque slot)
/// to the player it was revealed to, and to nobody else.
#[test]
fn req_core_004_revealed_card_only_to_those_who_know() {
    let mut f = Fixture::new();
    let zones = f.zones.clone();
    f.knowledge
        .add_known(&zones, f.p2_hand[1], P1)
        .expect("reveal");
    let v1 = f.view(Viewer::Player(P1));
    let opp = &v1.zones.hands["PLAYER_2"];
    assert_eq!(
        opp[0],
        HandEntryView::Hidden(HiddenCardView {
            slot_id: "HAND_2_0".to_owned(),
            hidden: false,
            card_def_id: Some("test.vanilla_red_3_1".to_owned()),
            known_because: Some("REVEALED".to_owned()),
        })
    );
    assert!(matches!(&opp[1], HandEntryView::Hidden(h) if h.hidden && h.card_def_id.is_none()));
    assert_eq!(opp.len(), 3);
    let json = v1.to_json().expect("json");
    assert!(!has_str(&json, &object_wire(f.p2_hand[1])));
    assert!(!has_str(&json, &card_wire(f.card_of(f.p2_hand[1]))));
    assert!(!f.json(Viewer::Spectator).contains("test.vanilla_red_3_1"));
}

/// REQ-CORE-004 (SRS 2.4): library set knowledge is exposed as sorted cardDefIds; known
/// positions only in the viewer's own library, never in another player's or the spectator's
/// view, and never as an object id.
#[test]
fn req_core_004_library_knowledge_and_positions() {
    let mut f = Fixture::new();
    let zones = f.zones.clone();
    f.knowledge
        .set_position_known(&zones, P1, P1, 0, f.p1_library[0])
        .expect("position");
    f.knowledge
        .add_known(&zones, f.p2_library[2], P1)
        .expect("known");
    let v = f.view(Viewer::Player(P1));
    assert_eq!(
        v.zones.libraries["PLAYER_1"].known_positions,
        Some(BTreeMap::from([(0, "test.vanilla_blue_1_3".to_owned())]))
    );
    assert_eq!(
        v.zones.libraries["PLAYER_1"].known_contents,
        vec!["test.vanilla_blue_1_3".to_owned()]
    );
    assert_eq!(
        v.zones.libraries["PLAYER_2"],
        LibraryView {
            count: 4,
            known_contents: vec!["test.vanilla_white_1_1".to_owned()],
            known_positions: None,
        }
    );
    let json = v.to_json().expect("json");
    assert!(json.contains("\"knownPositions\":{\"0\":\"test.vanilla_blue_1_3\"}"));
    for id in f.p1_library.iter().chain(&f.p2_library) {
        assert!(!has_str(&json, &object_wire(*id)));
    }
    for viewer in [Viewer::Player(P2), Viewer::Spectator] {
        let other = f.view(viewer);
        assert_eq!(other.zones.libraries["PLAYER_1"].known_positions, None);
        let json = other.to_json().expect("json");
        assert!(!json.contains("test.vanilla_blue_1_3"), "{viewer:?}");
    }
    // A player's own entry lists only what it knows (nothing here for P2).
    assert_eq!(
        f.view(Viewer::Player(P2)).zones.libraries["PLAYER_2"].known_positions,
        Some(BTreeMap::new())
    );
}

/// REQ-CORE-004 (CR 708.5): a face-down permanent is identified for its controller only;
/// everyone sees its object id, controller and face-down status. A face-down exiled card is
/// identified for nobody without a look permission (CR 406.3).
#[test]
fn req_core_004_face_down_hidden_from_non_controllers() {
    let f = Fixture::new();
    let haste = "test.haste_2_1";
    let owner = f.view(Viewer::Player(P2));
    let mine = on_field(&owner, f.p2_face_down);
    assert_eq!(mine.card_def_id.as_deref(), Some(haste));
    assert!(mine.status.face_down);
    for viewer in [Viewer::Player(P1), Viewer::Spectator] {
        let v = f.view(viewer);
        let o = on_field(&v, f.p2_face_down);
        assert!(o.status.face_down);
        assert_eq!(o.controller_id, "PLAYER_2");
        assert_eq!(o.card_id, None);
        assert_eq!(o.card_def_id, None);
        assert_eq!(o.definition_hash, None);
        assert_eq!(o.support_status, None);
        assert_eq!(o.evaluated_characteristics, None);
        assert!(o.memory.is_empty());
        assert!(!o.summoning_sick);
        let json = v.to_json().expect("json");
        assert!(!json.contains(haste), "{viewer:?}");
        assert!(!has_str(&json, &card_wire(f.card_of(f.p2_face_down))));
        let ex = v.zones.exile.first().expect("exiled");
        assert_eq!(ex.object_id, object_wire(f.p2_exiled));
        assert!(ex.status.face_down && ex.card_def_id.is_none());
    }
    assert!(owner.zones.exile[0].card_def_id.is_none());
    // With a look permission its owner identifies the exiled card.
    let mut f = f;
    let zones = f.zones.clone();
    f.knowledge
        .grant_look(&zones, f.p2_exiled, P2)
        .expect("look");
    let v = f.view(Viewer::Player(P2));
    assert_eq!(v.zones.exile[0].card_def_id.as_deref(), Some(haste));
    assert!(
        f.view(Viewer::Player(P1)).zones.exile[0]
            .card_def_id
            .is_none()
    );
}

/// REQ-NET-002, REQ-CORE-004: the spectator sees public information only: no hand contents,
/// no library knowledge, no identity of face-down objects, `viewerId` null.
#[test]
fn req_net_002_spectator_public_only() {
    let mut f = Fixture::new();
    let zones = f.zones.clone();
    f.knowledge
        .reveal_to_all(&zones, f.p1_library[1])
        .expect("reveal");
    f.knowledge
        .set_position_known(&zones, P1, P1, 0, f.p1_library[0])
        .expect("position");
    let v = f.view(Viewer::Spectator);
    assert_eq!(v.viewer_id, None);
    for (p, n) in [("PLAYER_1", 2), ("PLAYER_2", 3)] {
        let hand = &v.zones.hands[p];
        assert_eq!(hand.len(), n);
        assert!(
            hand.iter()
                .all(|e| matches!(e, HandEntryView::Hidden(h) if h.hidden))
        );
    }
    for lib in v.zones.libraries.values() {
        assert!(lib.known_contents.is_empty());
        assert!(lib.known_positions.is_none());
    }
    let creature = on_field(&v, f.p1_creature);
    assert_eq!(
        creature.card_def_id.as_deref(),
        Some("test.vanilla_green_2_2")
    );
    assert_eq!(v.zones.graveyards["PLAYER_1"].len(), 1);
    assert!(v.zones.graveyards["PLAYER_1"][0].card_def_id.is_some());
    let json = v.to_json().expect("json");
    assert!(json.contains("\"viewerId\":null"));
    for id in f.p1_hand.iter().chain(&f.p2_hand) {
        assert!(!has_str(&json, &object_wire(*id)));
    }
    assert!(!json.contains("test.vanilla_blue_1_3"));
    assert!(f.json(Viewer::Player(P2)).contains("test.vanilla_blue_1_3"));
}

/// REQ-NET-002: an unknown player viewer is an error naming only that id; a source without
/// players still gives a spectator view.
#[test]
fn req_net_002_unknown_player_error() {
    let f = Fixture::new();
    let e = project_view(&f.src(), Viewer::Player(PlayerId::new(9))).expect_err("unknown");
    assert_eq!(e, ViewError::UnknownPlayer(PlayerId::new(9)));
    assert_eq!(e.to_string(), "unknown player 9");
    let game = GameState::new(1, 1, 20).expect("game");
    let zones = Zones::new(&[], ZonesConfig::default());
    let src = ViewSource::new(
        &game,
        &zones,
        &f.permanents,
        &f.memories,
        &f.knowledge,
        &f.defs,
    );
    let v = project_view(&src, Viewer::Spectator).expect("view");
    assert!(v.zones.hands.is_empty());
    // A player of the game state that the zones do not know.
    assert!(project_view(&src, Viewer::Player(PlayerId::new(1))).is_err());
    // A player of the zones that the game state does not know.
    let zones = Zones::new(&[P1, PlayerId::new(5)], ZonesConfig::default());
    let src = ViewSource::new(
        &game,
        &zones,
        &f.permanents,
        &f.memories,
        &f.knowledge,
        &f.defs,
    );
    assert_eq!(
        project_view(&src, Viewer::Player(PlayerId::new(5))),
        Err(ViewError::UnknownPlayer(PlayerId::new(5)))
    );
}

/// REQ-NET-002: the omniscient state lists every object in full, libraries top first.
#[test]
fn req_net_002_omniscient_lists_everything() {
    let f = Fixture::new();
    let o = omniscient_state(&f.src()).expect("omniscient");
    let lib: Vec<String> = o.zones.libraries["PLAYER_2"]
        .iter()
        .map(|e| e.object_id.clone())
        .collect();
    let expected: Vec<String> = f.p2_library.iter().map(|&id| object_wire(id)).collect();
    assert_eq!(lib, expected);
    assert!(
        o.zones.hands["PLAYER_2"]
            .iter()
            .all(|e| e.card_def_id.as_deref() == Some("test.vanilla_red_3_1"))
    );
    assert_eq!(
        o.zones.exile[0].card_def_id.as_deref(),
        Some("test.haste_2_1")
    );
    assert_eq!(o.zones.battlefield.len(), 3);
    assert_eq!(o.zones.graveyards["PLAYER_1"].len(), 1);
    assert!(o.zones.stack.is_empty() && o.zones.command.is_empty());
}

// -------------------------------------------------------------------------------------------
// Objects: abilities, memory, status, combat (REQ-NET-002)
// -------------------------------------------------------------------------------------------

/// REQ-NET-002: ability descriptors carry ids, kinds, spans and keyword ids; an ACTIVATED
/// ability carries `isActivatableNow: false` for its controller without a priority offer and nothing for anyone else; never rules text.
#[test]
fn req_net_002_ability_descriptors() {
    let f = Fixture::new();
    let mine = on_field(&f.view(Viewer::Player(P2)), f.p2_land);
    let abilities = &mine
        .evaluated_characteristics
        .as_ref()
        .expect("chars")
        .abilities;
    assert_eq!(
        abilities,
        &vec![AbilityDescriptorView {
            ability_id: "a0".to_owned(),
            kind: "ACTIVATED".to_owned(),
            text_span: Some([0, 0]),
            keyword: None,
            is_activatable_now: Some(false),
            granted_by: None,
        }]
    );
    for viewer in [Viewer::Player(P1), Viewer::Spectator] {
        let theirs = on_field(&f.view(viewer), f.p2_land);
        let a = &theirs.evaluated_characteristics.expect("chars").abilities[0];
        assert_eq!(a.is_activatable_now, None, "{viewer:?}");
    }
    let o = omniscient_state(&f.src()).expect("o");
    let land = o
        .zones
        .battlefield
        .iter()
        .find(|e| e.object_id == object_wire(f.p2_land))
        .and_then(|e| e.evaluated_characteristics.clone())
        .expect("chars");
    assert_eq!(land.abilities[0].is_activatable_now, Some(false));
    assert_eq!(land.power, None);
    assert_eq!(land.base_power, None);
    // A keyword ability: the keyword id, no activatable flag.
    let ex = &o.zones.exile[0];
    let k = &ex
        .evaluated_characteristics
        .as_ref()
        .expect("chars")
        .abilities[0];
    assert_eq!(k.kind, "KEYWORD");
    assert_eq!(k.keyword.as_deref(), Some("HASTE"));
    assert_eq!(k.is_activatable_now, None);
}

/// REQ-NET-002 (CR 613.1f): a keyword granted by a continuous effect names the effect in
/// `grantedBy`; printed abilities do not.
#[test]
fn req_net_002_granted_ability_names_effect() {
    let mut f = Fixture::new();
    let ts = f.game.issue_timestamp().expect("ts");
    let flying = AbilityAST::Keyword(KeywordInstanceAST {
        base: AbilityBase::new("g1"),
        keyword: "FLYING".to_owned(),
        params: None,
    });
    let eid = f
        .game
        .register_effect(
            ContinuousEffect {
                source: None,
                controller: P1,
                timestamp: ts,
                layer: Layer::L6,
                is_cda: false,
                origin: EffectOrigin::Resolved,
                affected: Affected::Objects(BTreeSet::from([f.p1_creature])),
                modification: LayerModification::AddAbility(flying.clone()),
            },
            None,
        )
        .expect("registers");
    // A later grant of the same ability to another object is not this one's source.
    let ts = f.game.issue_timestamp().unwrap();
    f.game
        .register_effect(
            ContinuousEffect {
                source: None,
                controller: P1,
                timestamp: ts,
                layer: Layer::L6,
                is_cda: false,
                origin: EffectOrigin::Resolved,
                affected: Affected::Objects(BTreeSet::from([f.p2_land])),
                modification: LayerModification::AddAbility(flying),
            },
            None,
        )
        .unwrap();
    let creature = on_field(&f.view(Viewer::Player(P2)), f.p1_creature);
    let abilities = &creature
        .evaluated_characteristics
        .as_ref()
        .expect("chars")
        .abilities;
    assert_eq!(
        abilities,
        &vec![AbilityDescriptorView {
            ability_id: "g1".to_owned(),
            kind: "KEYWORD".to_owned(),
            text_span: None,
            keyword: Some("FLYING".to_owned()),
            is_activatable_now: None,
            granted_by: Some(effect_wire(eid)),
        }]
    );
}

/// REQ-NET-002 (CR 302.6, 702.10c): summoning sickness comes from continuous control since the
/// controller's most recent turn (or haste); it is never stored.
#[test]
fn req_net_002_summoning_sickness_from_control() {
    let mut f = Fixture::new();
    let sick = |f: &Fixture| on_field(&f.view(Viewer::Player(P1)), f.p1_creature).summoning_sick;
    // Turn 0, no turn of P1 yet: sick.
    assert!(sick(&f));
    // P1's turn 1 began after it came under P1's control at turn 0: not sick.
    f.game.set_turn_number(1);
    f.game.set_active_player(Some(P1)).expect("active");
    assert!(!sick(&f));
    // P2's turn 2: P1's most recent turn is not in the (empty) log, so it counts as none.
    f.game.set_turn_number(2);
    f.game.set_active_player(Some(P2)).expect("active");
    assert!(sick(&f));
    // A land is never sick; a face-up haste creature is never sick.
    assert!(!on_field(&f.view(Viewer::Player(P2)), f.p2_land).summoning_sick);
    let haste = f.add(HASTE, P1, Fixture::to(ZoneKind::Battlefield));
    f.permanents.enter(haste, P1, 2).expect("enters");
    assert!(!on_field(&f.view(Viewer::Player(P1)), haste).summoning_sick);
    // Hand objects are never sick.
    let v = f.view(Viewer::Player(P1));
    assert!(v.zones.hands["PLAYER_1"].iter().all(|e| matches!(
        e,
        HandEntryView::Visible(o) if !o.summoning_sick
    )));
}

/// REQ-NET-002, REQ-CORE-004: memory shows the remembered choices of identifiable objects only;
/// an object the viewer cannot identify shows `{}`.
#[test]
fn req_net_002_memory_only_for_identifiable_objects() {
    let mut f = Fixture::new();
    let m = f.memories.get_mut_or_default(f.p1_creature);
    m.set_choice("color", ChoiceValue::Color("U".to_owned()));
    m.set_persistent_choice("player", ChoiceValue::Player(P2));
    m.set_choice("n", ChoiceValue::Number(-3));
    m.set_choice("mode", ChoiceValue::Mode(2));
    m.set_choice("type", ChoiceValue::CreatureType("Elf".to_owned()));
    m.set_choice("name", ChoiceValue::CardName("test.named".to_owned()));
    m.set_choice("anchor", ChoiceValue::Anchor("north".to_owned()));
    f.memories
        .get_mut_or_default(f.p2_face_down)
        .set_choice("secret", ChoiceValue::Color("B".to_owned()));
    let v = f.view(Viewer::Player(P1));
    let c = |kind: &str, value: &str| MemoryChoiceView {
        kind: kind.to_owned(),
        value: value.to_owned(),
    };
    assert_eq!(
        on_field(&v, f.p1_creature).memory,
        BTreeMap::from([
            ("anchor".to_owned(), c("ANCHOR", "north")),
            ("color".to_owned(), c("COLOR", "U")),
            ("mode".to_owned(), c("MODE", "2")),
            ("n".to_owned(), c("NUMBER", "-3")),
            ("name".to_owned(), c("CARD_NAME", "test.named")),
            ("player".to_owned(), c("PLAYER", "PLAYER_2")),
            ("type".to_owned(), c("CREATURE_TYPE", "Elf")),
        ])
    );
    assert!(!v.to_json().expect("json").contains("secret"));
    assert!(f.json(Viewer::Player(P2)).contains("secret"));
}

/// REQ-NET-002: status, designations, attachments and combat state of permanents.
#[test]
fn req_net_002_status_designations_attachments_combat() {
    let mut f = Fixture::new();
    f.permanents.set_tapped(f.p1_creature, true).expect("tap");
    f.permanents
        .set_designation(
            f.p1_creature,
            "goadedBy",
            DesignationValue::Text("PLAYER_2".to_owned()),
        )
        .expect("designation");
    f.permanents
        .set_designation(f.p1_creature, "classLevel", DesignationValue::Int(2))
        .expect("designation");
    f.permanents
        .set_designation(f.p1_creature, "solved", DesignationValue::Flag)
        .expect("designation");
    f.permanents
        .set_attack(
            f.p1_creature,
            AttackState::Attacking(Some(AttackTarget::Player(P2))),
        )
        .expect("attack");
    f.permanents
        .attach(f.p2_land, AttachTarget::Permanent(f.p1_creature))
        .expect("attach");
    let v = f.view(Viewer::Spectator);
    let c = on_field(&v, f.p1_creature);
    assert!(c.status.tapped);
    assert_eq!(
        c.designations["goadedBy"],
        DesignationValueView::Text("PLAYER_2".to_owned())
    );
    assert_eq!(c.designations["classLevel"], DesignationValueView::Int(2));
    assert_eq!(c.designations["solved"], DesignationValueView::Flag(true));
    assert_eq!(
        c.combat_state,
        CombatStateView {
            attacking: Some("PLAYER_2".to_owned()),
            blocking: Vec::new(),
            blocked: Some(false),
        }
    );
    assert_eq!(c.attachments, vec![object_wire(f.p2_land)]);
    assert_eq!(
        on_field(&v, f.p2_land).attached_to,
        Some(object_wire(f.p1_creature))
    );
    let json = v.to_json().expect("json");
    assert_eq!(RedactedGameStateView::from_json(&json).expect("decodes"), v);
    let mp = v.to_msgpack().expect("mp");
    assert_eq!(
        RedactedGameStateView::from_msgpack(&mp).expect("decodes"),
        v
    );

    let mut f = Fixture::new();
    f.permanents
        .set_attack(f.p2_land, AttackState::Attacking(None))
        .expect("attack");
    f.permanents
        .set_attack(
            f.p2_face_down,
            AttackState::Attacking(Some(AttackTarget::Permanent(f.p1_creature))),
        )
        .expect("attack");
    f.permanents
        .set_blocking(f.p1_creature, &[f.p2_land])
        .expect("block");
    f.permanents
        .attach(f.p2_land, AttachTarget::Player(P1))
        .expect("attach");
    let v = f.view(Viewer::Player(P1));
    assert_eq!(
        on_field(&v, f.p2_land).combat_state.attacking.as_deref(),
        Some("REMOVED")
    );
    assert_eq!(
        on_field(&v, f.p2_face_down).combat_state.attacking,
        Some(object_wire(f.p1_creature))
    );
    let blocker = on_field(&v, f.p1_creature);
    assert_eq!(blocker.combat_state.blocking, vec![object_wire(f.p2_land)]);
    assert_eq!(blocker.combat_state.blocked, None);
    assert_eq!(
        on_field(&v, f.p2_land).attached_to.as_deref(),
        Some("PLAYER_1")
    );
}

/// REQ-NET-002: player designations, counters, the monarch and the initiative.
#[test]
fn req_net_002_player_designations() {
    let mut f = Fixture::new();
    {
        let mut p = f.game.player_mut(P2).expect("p2");
        p.set_designation(crate::sba::SPEED, DesignationValue::Int(3));
        p.set_designation(crate::designations::CITYS_BLESSING, DesignationValue::Flag);
        p.set_designation(
            crate::designations::RING_TEMPT_COUNT,
            DesignationValue::Int(2),
        );
        p.set_designation(crate::designations::MONARCH, DesignationValue::Flag);
        p.set_designation(crate::sba::LOST_THE_GAME, DesignationValue::Flag);
        p.set_counter("POISON", 4);
    }
    let v = f.view(Viewer::Spectator);
    let p2 = &v.players[1];
    assert_eq!(
        p2.designations,
        PlayerDesignationsView {
            companion: None,
            companion_options: BTreeMap::new(),
            speed: Some(3),
            citys_blessing: true,
            ring_tempt_count: 2,
        }
    );
    assert!(!p2.in_game);
    assert_eq!(p2.counters["POISON"], 4);
    assert_eq!(v.turn_info.monarch.as_deref(), Some("PLAYER_2"));
    assert_eq!(v.turn_info.initiative, None);
    assert_eq!(v.players[0].designations.speed, None);
}

/// REQ-NET-002: phase and step names; without an event state they are null.
#[test]
fn req_net_002_phase_and_step_names() {
    let f = Fixture::new();
    let v = project_view(
        &ViewSource::new(
            &f.game,
            &f.zones,
            &f.permanents,
            &f.memories,
            &f.knowledge,
            &f.defs,
        ),
        Viewer::Spectator,
    )
    .expect("view");
    assert_eq!(v.turn_info.phase, None);
    assert_eq!(v.turn_info.step, None);
    let phases = [
        (Phase::Beginning, "BEGINNING"),
        (Phase::PrecombatMain, "PRECOMBAT_MAIN"),
        (Phase::Combat, "COMBAT"),
        (Phase::PostcombatMain, "POSTCOMBAT_MAIN"),
        (Phase::Ending, "ENDING"),
    ];
    for (p, name) in phases {
        assert_eq!(super::build::phase_wire(p), name);
    }
    let steps = [
        (Step::Untap, "UNTAP"),
        (Step::Upkeep, "UPKEEP"),
        (Step::Draw, "DRAW"),
        (Step::BeginningOfCombat, "BEGINNING_OF_COMBAT"),
        (Step::DeclareAttackers, "DECLARE_ATTACKERS"),
        (Step::DeclareBlockers, "DECLARE_BLOCKERS"),
        (Step::FirstStrikeDamage, "FIRST_STRIKE_DAMAGE"),
        (Step::CombatDamage, "COMBAT_DAMAGE"),
        (Step::EndOfCombat, "END_OF_COMBAT"),
        (Step::End, "END"),
        (Step::Cleanup, "CLEANUP"),
    ];
    for (s, name) in steps {
        assert_eq!(super::build::step_wire(s), name);
    }
}

// -------------------------------------------------------------------------------------------
// Untrusted decoding (R12)
// -------------------------------------------------------------------------------------------

/// REQ-NET-002, R12: a bounded run of random bytes, truncations of valid encodings, oversized
/// input and deeply nested input are refused with an error and never panic.
#[test]
fn req_net_002_decoders_survive_untrusted_bytes() {
    let mut rng = SplitMix64::new(0x5eed_0078);
    for _ in 0..2_000 {
        let len = usize::try_from(rng.next_u64() % 256).expect("small");
        let bytes: Vec<u8> = (0..len)
            .map(|_| u8::try_from(rng.next_u64() & 0xff).expect("byte"))
            .collect();
        assert!(RedactedGameStateView::from_msgpack(&bytes).is_err());
        assert!(OmniscientGameState::from_msgpack(&bytes).is_err());
        let text = String::from_utf8_lossy(&bytes);
        assert!(RedactedGameStateView::from_json(&text).is_err());
        assert!(OmniscientGameState::from_json(&text).is_err());
    }
    let f = Fixture::new();
    let v = f.view(Viewer::Player(P1));
    let json = v.to_json().expect("json");
    let mp = v.to_msgpack().expect("mp");
    for cut in (0..json.len()).step_by(97) {
        assert!(RedactedGameStateView::from_json(&json[..cut]).is_err());
    }
    for cut in (0..mp.len()).step_by(89) {
        assert!(RedactedGameStateView::from_msgpack(&mp[..cut]).is_err());
    }
    // Bit flips of a valid encoding: never a panic.
    for i in (0..mp.len()).step_by(13) {
        let mut flipped = mp.clone();
        flipped[i] ^= 0x5a;
        let _ = RedactedGameStateView::from_msgpack(&flipped);
    }
    let mut long = mp.clone();
    long.push(0xc0);
    assert!(RedactedGameStateView::from_msgpack(&long).is_err());
    let extra = json.replacen('{', "{\"leak\":1,", 1);
    assert!(RedactedGameStateView::from_json(&extra).is_err());
    let big = " ".repeat(MAX_VIEW_BYTES + 1);
    assert!(matches!(
        RedactedGameStateView::from_json(&big),
        Err(ViewError::TooLarge { .. })
    ));
    assert!(matches!(
        OmniscientGameState::from_msgpack(big.as_bytes()),
        Err(ViewError::TooLarge { .. })
    ));
    let nested_json = "[".repeat(100_000);
    assert!(RedactedGameStateView::from_json(&nested_json).is_err());
    let nested_obj = "{\"a\":".repeat(100_000);
    assert!(OmniscientGameState::from_json(&nested_obj).is_err());
    let nested_mp = vec![0x91_u8; 100_000];
    assert!(RedactedGameStateView::from_msgpack(&nested_mp).is_err());
    let nested_map: Vec<u8> = std::iter::repeat_n([0x81_u8, 0xa1, b'a'], 50_000)
        .flatten()
        .collect();
    assert!(OmniscientGameState::from_msgpack(&nested_map).is_err());
    for e in [
        ViewError::Encode("x".to_owned()),
        ViewError::Decode("y".to_owned()),
        ViewError::TooLarge { len: 2, max: 1 },
    ] {
        assert!(!e.to_string().is_empty());
    }
}

/// REQ-NET-002: a host with no play tracking retains the original wire values. An explicitly
/// tracked empty map means no lands played yet. No other bytes should change.
#[test]
fn req_net_002_untracked_play_wire_compatibility() {
    let f = Fixture::new();
    let pools = BTreeMap::new();
    let lands = BTreeMap::new();
    let rules = RuleSet::default();
    let src = f.src().with_play_state(&pools, &lands, &rules);
    for viewer in VIEWERS {
        let old = f.view(viewer);
        assert_eq!(old.turn_info.day_night, None);
        let mut tracked = project_view(&src, viewer).expect("tracked");
        for player in &mut tracked.players {
            assert_eq!(player.lands_played_this_turn.take(), Some(0));
            assert!(player.mana_pool.is_empty());
            assert_eq!((player.land_plays_allowed, player.max_hand_size), (1, 7));
        }
        assert_eq!(old.to_json(), tracked.to_json());
        assert_eq!(old.to_msgpack(), tracked.to_msgpack());
    }
}

/// REQ-NET-002: day/night and mana are public in all player, spectator and trusted views.
/// Differing sources and riders cannot reveal private identifiers through pool grouping.
#[test]
fn req_net_002_play_state_mana_and_designation() {
    use crate::mana::{ManaRestriction, ManaRider, ManaType, ManaUnit};

    let f = Fixture::new();
    let mut pool = ManaPool::new();
    for kind in ManaType::ALL {
        pool.add(ManaUnit::new(kind, f.p1_creature));
    }
    pool.add(
        ManaUnit::new(ManaType::Black, f.p2_face_down)
            .snow()
            .with_rider(ManaRider::new("private")),
    );
    pool.add(
        ManaUnit::new(ManaType::Black, f.p1_creature)
            .restricted(ManaRestriction::only_for(["spell:artifact"]))
            .restricted(ManaRestriction::only_for(["spell", "ability"])),
    );
    pool.add(
        ManaUnit::new(ManaType::Colorless, f.p2_land).restricted(ManaRestriction::only_for([])),
    );
    let pools = BTreeMap::from([(P2, pool)]);
    let lands = BTreeMap::from([(P1, 2)]);
    let rules = RuleSet::default();
    for (designation, expected) in [
        (DayNight::Neither, "NEITHER"),
        (DayNight::Day, "DAY"),
        (DayNight::Night, "NIGHT"),
    ] {
        let src = f
            .src()
            .with_play_state(&pools, &lands, &rules)
            .with_day_night(designation);
        let all = omniscient_state(&src).expect("state");
        assert_eq!(all.turn_info.day_night.as_deref(), Some(expected));
        assert_eq!(all.players[0].lands_played_this_turn, Some(2));
        assert!(all.players[0].mana_pool.is_empty());
        assert_eq!(all.players[1].lands_played_this_turn, Some(0));
        let entries = &all.players[1].mana_pool;
        assert_eq!(
            entries
                .iter()
                .map(|e| (e.color.as_str(), e.amount))
                .collect::<Vec<_>>(),
            [
                ("W", 1),
                ("U", 1),
                ("B", 2),
                ("B", 1),
                ("R", 1),
                ("G", 1),
                ("C", 1),
                ("C", 1)
            ]
        );
        assert!(entries[2].restrictions.is_empty());
        assert_eq!(
            entries[3].restrictions,
            ["spell:artifact", r#"["ability","spell"]"#]
        );
        assert_eq!(entries[7].restrictions, ["[]"]);
        for viewer in VIEWERS {
            let v = project_view(&src, viewer).expect("player or spectator");
            assert_eq!(v.players, all.players);
            assert_eq!(v.turn_info, all.turn_info);
            assert!(!v.to_json().expect("json").contains("private"));
        }
    }
}

/// REQ-NET-002: player-specific limits are taken from the same rule set as the host.
#[test]
fn req_net_002_play_limits() {
    use crate::layers::{
        PlayerAffected, PostLayerEffects, PostLayerEnvironment, RuleEffect, build_rule_set,
    };
    use fineprint_base::ids::{EffectId, Timestamp};
    use fineprint_dsl::ability::{RuleKind, RuleModification};
    use fineprint_dsl::expr::PlayerSelectorAST;

    struct Seats;
    impl PostLayerEnvironment for Seats {
        fn players(&self) -> Vec<PlayerId> {
            vec![P1, P2]
        }
        fn matches_player(
            &self,
            _: &PlayerSelectorAST,
            _: PlayerId,
            _: Option<ObjectId>,
            _: PlayerId,
        ) -> bool {
            unreachable!("fixed players only")
        }
    }
    let mut effects = PostLayerEffects::new();
    for (id, player, kind, param, value) in [
        (1, P1, RuleKind::AdditionalLandPlay, "count", 2_i64.into()),
        (2, P2, RuleKind::MaxHandSize, "set", 4_i64.into()),
        (3, P1, RuleKind::MaxHandSize, "unlimited", true.into()),
    ] {
        let mut modification = RuleModification::new(kind);
        modification.params.insert(param.to_owned(), value);
        effects
            .register_rule(
                EffectId::new(id),
                RuleEffect {
                    source: None,
                    controller: P1,
                    timestamp: Timestamp::new(id),
                    origin: EffectOrigin::Resolved,
                    players: PlayerAffected::Fixed(BTreeSet::from([player])),
                    modification,
                },
            )
            .expect("rule");
    }
    let rules = build_rule_set(&effects, &Seats);
    let f = Fixture::new();
    let src = f.src();
    let v = project_view(
        &src.with_play_state(&BTreeMap::new(), &BTreeMap::new(), &rules),
        Viewer::Spectator,
    )
    .expect("public");
    assert_eq!(v.players[0].land_plays_allowed, 3);
    assert_eq!(v.players[0].max_hand_size, i64::MAX);
    assert_eq!(v.players[1].land_plays_allowed, 1);
    assert_eq!(v.players[1].max_hand_size, 4);
}

#[test]
fn req_net_002_core_004_mixed_stack_keeps_private_sources_hidden() {
    use crate::resolve::{EntryKind, SpellFacts, StackEntry};
    use crate::triggers::{PendingTrigger, TriggerOrigin};
    let mut f = Fixture::new();
    let spell = f.add(GREEN, P1, Fixture::to(ZoneKind::Stack));
    let card = StackEntry {
        id: spell,
        owner: P1,
        controller: P1,
        source: None,
        kind: EntryKind::Spell(SpellFacts::instant_or_sorcery()),
        targets: vec![],
        has_intervening_if: false,
        instructions: vec![],
    };
    let trigger = |origin, id, source| StackEntry {
        id: ObjectId::new(id),
        owner: P2,
        controller: P2,
        source: Some(source),
        kind: EntryKind::Triggered(PendingTrigger {
            snapshot: None,
            occurrences: vec![],
            origin,
            controller: P2,
            source: Some(source),
            ability_id: "secret-trigger".into(),
            bindings: BTreeMap::new(),
            optional: false,
            responds_to_trigger: false,
            targets: vec![],
            modes: None,
        }),
        ..card.clone()
    };
    let activated = StackEntry {
        id: ObjectId::new(100),
        source: Some(f.p2_face_down),
        kind: EntryKind::Activated,
        ..card.clone()
    };
    let copy = StackEntry {
        id: ObjectId::new(103),
        controller: P2,
        ..activated.clone()
    };
    let entries = [
        activated,
        card.clone(),
        trigger(TriggerOrigin::Delayed, 101, f.p2_hand[0]),
        trigger(TriggerOrigin::Reflexive, 102, f.p2_hand[0]),
        copy,
    ];
    let src = f.src().with_stack(&entries);
    let check = |stack: &[ObjectEntryView], ordinary: &[ObjectEntryView]| {
        assert_eq!(
            stack
                .iter()
                .map(|item| item.object_id.clone())
                .collect::<Vec<_>>(),
            entries
                .iter()
                .rev()
                .map(|item| object_wire(item.id))
                .collect::<Vec<_>>()
        );
        assert_eq!(&stack[3..4], ordinary);
        assert_eq!(stack[0].controller_id, player_wire(P2));
        assert_eq!(stack[0].owner_id, player_wire(P1));
        for item in stack
            .iter()
            .filter(|item| item.object_id != object_wire(spell))
        {
            let json = serde_json::to_string(item).unwrap();
            assert!(!json.contains("secret-trigger"));
            assert!(!json.contains("cardId"));
            assert!(item.card_def_id.is_none() && item.evaluated_characteristics.is_none());
            assert!(item.memory.is_empty() && item.definition_hash.is_none());
        }
    };
    for viewer in VIEWERS {
        let view = project_view(&src, viewer).unwrap();
        let events = redact_events(
            &src,
            &[OmniscientEvent::TriggerPutOnStack {
                controller: P2,
                source: f.p2_hand[0],
                stack_object: entries[2].id,
                announcement: None,
                ability_id: "secret-trigger".into(),
            }],
            viewer,
        )
        .unwrap();
        let EngineDomainEvent::TriggerPutOnStack {
            stack_object_id,
            source_id,
            ability_id,
            ..
        } = &events[0]
        else {
            panic!("trigger")
        };
        assert_eq!(*stack_object_id, Some(object_wire(entries[2].id)));
        if viewer != Viewer::Player(P2) {
            assert_eq!((source_id, ability_id), (&None, &None));
        }
        let wire = view.to_json().unwrap();
        let restored = RedactedGameStateView::from_json(&wire).unwrap();
        check(&restored.zones.stack, &f.view(viewer).zones.stack);
        let only_spell = f.src().with_stack(&entries[1..2]);
        assert_eq!(
            project_view(&only_spell, viewer)
                .unwrap()
                .to_json()
                .unwrap(),
            f.json(viewer)
        );
        let after_counter = f.src().with_stack(&entries[..4]);
        assert_eq!(
            project_view(&after_counter, viewer).unwrap().zones.stack,
            restored.zones.stack[1..]
        );
    }
    let wire = omniscient_state(&src).unwrap().to_json().unwrap();
    let restored = OmniscientGameState::from_json(&wire).unwrap();
    check(
        &restored.zones.stack,
        &omniscient_state(&f.src()).unwrap().zones.stack,
    );
}

/// REQ-NET-002: spell history contributes its announced X only while on the stack.
#[test]
fn req_net_002_stack_announced_mana_value() {
    let mut f = Fixture::new();
    let spell = f.add(GREEN, P1, Fixture::to(ZoneKind::Stack));
    for id in [spell, f.p1_creature] {
        let card = f.zones.object(id).unwrap().card;
        f.defs.get_mut(&card).unwrap().faces[0].mana_cost =
            Some(fineprint_dsl::mana::ManaCostDSL::parse("{X}{G}").unwrap());
        f.memories
            .get_mut_or_default(id)
            .set_spell_history(crate::memory::SpellHistory {
                x_value: Some(4),
                ..Default::default()
            });
    }
    let v = f.view(Viewer::Player(P2));
    let value =
        |entry: &ObjectEntryView| entry.evaluated_characteristics.as_ref().unwrap().mana_value;
    assert_eq!(value(&v.zones.stack[0]), 5);
    assert_eq!(value(&on_field(&v, f.p1_creature)), 1);
}

/// REQ-CORE-004, REQ-NET-004: control changes transfer implicit visibility only.
#[test]
fn req_core_004_live_control_projection() {
    let mut f = Fixture::new();
    let id = f.p2_face_down;
    f.permanents.set_controller(id, P1, 1).unwrap();
    for (viewer, visible) in [(P1, true), (P2, false)] {
        let o = on_field(&f.view(Viewer::Player(viewer)), id);
        assert_eq!(o.controller_id, player_wire(P1));
        assert_eq!(o.card_id.is_some(), visible);
    }
    f.knowledge.add_known(&f.zones, id, P2).unwrap();
    assert!(on_field(&f.view(Viewer::Player(P2)), id).card_id.is_some());
    let mut ctrl = crate::turn::PlayerControl::new();
    ctrl.add_control_effect(P2, P1);
    ctrl.begin_turn(P2);
    let source = f.p2_hand[0];
    let ev = OmniscientEvent::TriggerPutOnStack {
        controller: P2,
        source,
        stack_object: id,
        ability_id: "test".into(),
        announcement: None,
    };
    let events = redact_events(&f.src().with_control(&ctrl), &[ev], Viewer::Player(P1)).unwrap();
    assert!(
        matches!(&events[0],EngineDomainEvent::TriggerPutOnStack {source_id:Some(s), ..} if *s==object_wire(source))
    );
}
