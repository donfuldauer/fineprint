// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: the projection V(S, P) against `Knowledge` (REQ-CORE-004; SRS 2.4) and its wire
//! form (REQ-NET-002): hands, libraries (set knowledge, own known positions, shuffle),
//! face-down objects, the spectator, and non-interference of hidden cards. Black-box: written
//! from the FP-078 brief only (requirements D and E).
//!
//! The oracle of "may identify" is exactly `Knowledge::can_identify` (the spectator: public
//! face-up objects only); positions are `Knowledge::position_known`. Readings chosen (R8, most
//! protective of hidden information): see the header of `spec_view_support.rs`; in addition, a
//! card revealed to all players is still not identified for the spectator (brief: a spectator
//! has no knowledge beyond public information).

#[path = "spec_view_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::view::Viewer;
use fineprint_core::zones::ZoneKind;
use serde_json::{Value, json};
use support::*;

fn jview(w: &World, v: Viewer) -> Value {
    parse(&w.view(v).to_json().expect("to_json"))
}

/// Runs the full checker for every viewer of the world and asserts no violation.
fn assert_clean(w: &World, ctx: &str) {
    let omni = omni_json(&w.omni());
    for v in w.viewers() {
        let bad = check_all(&w.oracle(v), &w.view(v), &omni);
        assert!(bad.is_empty(), "{ctx} {v:?}: {bad:#?}");
    }
}

fn entry(arr: &Value, id: ObjectId) -> &Value {
    arr.as_array()
        .expect("array")
        .iter()
        .find(|e| e["objectId"] == json!(ostr(id)))
        .unwrap_or_else(|| panic!("{} listed", ostr(id)))
}

/// REQ-CORE-004 (SRS 2.4): the own hand is always identified (full views with their
/// ObjectIds); an opponent's hand shows its true count of opaque entries with no ObjectId;
/// a card revealed to one player (`add_known`) is identified for that player only, as
/// `{hidden: false, cardDefId, knownBecause}`; `reveal_to_all` identifies it for every player
/// but not for the spectator.
#[test]
fn view_hands_own_identified_opponent_only_via_knowledge() {
    let mut w = World::new(1);
    let mine: Vec<ObjectId> = (1..=2)
        .map(|d| w.put(d, P1, World::at(ZoneKind::Hand)))
        .collect();
    let theirs: Vec<ObjectId> = (7..=9)
        .map(|d| w.put(d, P2, World::at(ZoneKind::Hand)))
        .collect();
    assert_clean(&w, "initial");
    let j = jview(&w, Viewer::Player(P1));
    let own = j["zones"]["hands"]["PLAYER_1"]
        .as_array()
        .expect("own hand");
    for id in &mine {
        let e = entry(&j["zones"]["hands"]["PLAYER_1"], *id);
        assert!(e["cardDefId"].is_string());
    }
    assert_eq!(own.len(), 2);
    let opp = j["zones"]["hands"]["PLAYER_2"]
        .as_array()
        .expect("opp hand");
    assert_eq!(opp.len(), 3);
    for e in opp {
        assert_eq!(e["hidden"], json!(true));
        assert!(e["cardDefId"].is_null());
        assert!(!e.to_string().contains("OBJ_"));
    }

    // Reveal one card of P2's hand to P1 only.
    w.k.add_known(&w.zones, theirs[1], P1).expect("add_known");
    assert_clean(&w, "after add_known");
    let j = jview(&w, Viewer::Player(P1));
    let opp = j["zones"]["hands"]["PLAYER_2"]
        .as_array()
        .expect("opp hand");
    let shown: Vec<&Value> = opp.iter().filter(|e| e["hidden"] == json!(false)).collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["cardDefId"], json!(def_id(8)));
    assert!(shown[0]["knownBecause"].is_string(), "{}", shown[0]);
    assert!(!shown[0].to_string().contains("OBJ_"), "opaque slot id");
    let s = jview(&w, Viewer::Spectator);
    assert!(!s.to_string().contains(&def_id(8)));

    // Reveal another to all players: both players identify it, the spectator does not.
    w.k.reveal_to_all(&w.zones, theirs[2])
        .expect("reveal_to_all");
    assert_clean(&w, "after reveal_to_all");
    let j1 = jview(&w, Viewer::Player(P1));
    let ids: Vec<&Value> = j1["zones"]["hands"]["PLAYER_2"]
        .as_array()
        .expect("hand")
        .iter()
        .filter_map(|e| e.get("cardDefId").filter(|d| !d.is_null()))
        .collect();
    assert_eq!(ids.len(), 2);
    let s = jview(&w, Viewer::Spectator);
    for p in ["PLAYER_1", "PLAYER_2"] {
        for e in s["zones"]["hands"][p].as_array().expect("hand") {
            assert_eq!(e["hidden"], json!(true));
        }
    }
    assert!(!s.to_string().contains(&def_id(9)));
}

/// REQ-CORE-004 (SRS 2.4, CR 708.5 as cited by the knowledge module): a face-down permanent is
/// listed by its ObjectId for everyone with status.faceDown true; only its controller (who may
/// look at it) sees its cardDefId; the owner who does not control it and the spectator do not.
#[test]
fn view_face_down_permanent_identified_by_controller_only() {
    let mut w = World::new(2);
    let fd = w.put(10, P1, World::face_down(ZoneKind::Battlefield, Some(P2)));
    w.remember(fd);
    assert_clean(&w, "face-down permanent");
    for v in w.viewers() {
        let j = jview(&w, v);
        let e = entry(&j["zones"]["battlefield"], fd);
        assert_eq!(e["status"]["faceDown"], json!(true));
        if v == Viewer::Player(P2) {
            assert_eq!(e["cardDefId"], json!(def_id(10)));
        } else {
            assert!(e["cardDefId"].is_null(), "{v:?}: {e}");
            assert!(!j.to_string().contains(&def_id(10)), "{v:?}");
            assert!(!j.to_string().contains(&def_name(10)), "{v:?}");
            assert!(
                !j.to_string().contains(&w.memo[&fd]),
                "{v:?}: memory is identity"
            );
        }
    }
}

/// REQ-CORE-004 (SRS 2.4: face-down exiled cards stay hidden, along with whatever permissions
/// let specific players look at them): a face-down exiled card is hidden from everyone, its
/// owner included, until `grant_look` lets one player identify it.
#[test]
fn view_hidden_exile_and_look_permission() {
    let mut w = World::new(3);
    let x = w.put(11, P1, World::face_down(ZoneKind::Exile, None));
    assert_clean(&w, "hidden exile");
    for v in w.viewers() {
        let j = jview(&w, v);
        assert!(
            entry(&j["zones"]["exile"], x)["cardDefId"].is_null(),
            "{v:?}"
        );
        assert!(!j.to_string().contains(&def_id(11)));
    }
    w.k.grant_look(&w.zones, x, P2).expect("grant_look");
    assert_clean(&w, "after grant_look");
    let j2 = jview(&w, Viewer::Player(P2));
    assert_eq!(
        entry(&j2["zones"]["exile"], x)["cardDefId"],
        json!(def_id(11))
    );
    let j1 = jview(&w, Viewer::Player(P1));
    assert!(entry(&j1["zones"]["exile"], x)["cardDefId"].is_null());
}

/// REQ-CORE-004 (SRS 2.4): library views expose the true count and set knowledge only;
/// `knownPositions` appears only in the viewer's own library and only for the positions it
/// knows; knownContents is sorted by cardDefId, not by position; after a shuffle no view has
/// a known position for that library while the set knowledge is unchanged.
#[test]
fn view_library_set_knowledge_positions_and_shuffle() {
    let mut w = World::new(4);
    // P1's library top-first: definitions 5, 4, 3, 2, 1 (position order != sorted order).
    let lib1: Vec<ObjectId> = (1..=5)
        .rev()
        .map(|d| w.put(d, P1, World::bottom(ZoneKind::Library)))
        .collect();
    let _lib2: Vec<ObjectId> = (7..=11)
        .map(|d| w.put(d, P2, World::bottom(ZoneKind::Library)))
        .collect();
    w.put(6, P1, World::at(ZoneKind::Hand));
    w.put(12, P2, World::at(ZoneKind::Hand));
    // P1 looks at its top two cards; P2 looks at P1's card at index 3.
    w.k.set_position_known(&w.zones, P1, P1, 0, lib1[0])
        .expect("pos");
    w.k.set_position_known(&w.zones, P1, P1, 1, lib1[1])
        .expect("pos");
    w.k.set_position_known(&w.zones, P2, P1, 3, lib1[3])
        .expect("pos");
    assert_clean(&w, "positions known");

    let j1 = jview(&w, Viewer::Player(P1));
    let l = &j1["zones"]["libraries"]["PLAYER_1"];
    assert_eq!(l["count"].as_u64(), Some(5));
    assert_eq!(
        l["knownContents"],
        json!([def_id(4), def_id(5)]),
        "sorted, not by position"
    );
    let keys: Vec<&String> = l["knownPositions"]
        .as_object()
        .expect("map")
        .keys()
        .collect();
    assert_eq!(keys, vec!["0", "1"]);
    assert!(is_empty_like(
        &j1["zones"]["libraries"]["PLAYER_2"]["knownContents"]
    ));
    assert!(is_empty_like(
        &j1["zones"]["libraries"]["PLAYER_2"]["knownPositions"]
    ));

    let j2 = jview(&w, Viewer::Player(P2));
    let l = &j2["zones"]["libraries"]["PLAYER_1"];
    assert_eq!(l["knownContents"], json!([def_id(2)]));
    assert!(
        is_empty_like(&l["knownPositions"]),
        "no position in another's library"
    );
    assert!(!l.to_string().contains("OBJ_"));

    let sp = jview(&w, Viewer::Spectator);
    for p in ["PLAYER_1", "PLAYER_2"] {
        assert!(is_empty_like(&sp["zones"]["libraries"][p]["knownContents"]));
        assert!(is_empty_like(
            &sp["zones"]["libraries"][p]["knownPositions"]
        ));
    }

    // Shuffle P1's library: positions gone for every viewer, set knowledge unchanged.
    w.k.shuffle_library(&w.zones, P1, &[]).expect("shuffle");
    assert_clean(&w, "after shuffle");
    for v in w.viewers() {
        let j = jview(&w, v);
        assert!(
            is_empty_like(&j["zones"]["libraries"]["PLAYER_1"]["knownPositions"]),
            "{v:?}: no known position after the shuffle"
        );
    }
    let j1 = jview(&w, Viewer::Player(P1));
    assert_eq!(
        j1["zones"]["libraries"]["PLAYER_1"]["knownContents"],
        json!([def_id(4), def_id(5)])
    );
    let j2 = jview(&w, Viewer::Player(P2));
    assert_eq!(
        j2["zones"]["libraries"]["PLAYER_1"]["knownContents"],
        json!([def_id(2)])
    );
}

/// A world for the non-interference property: P1's public and own-hand objects first (same
/// ids in every variant), one P2 hand card known to P1, then P1's library and P2's other hidden
/// cards with the given definitions, created hand-first or library-first.
fn interference_world(p1_lib: &[usize], p2_hidden: &[usize], library_first: bool) -> World {
    let mut w = World::new(77);
    w.put(1, P1, World::at(ZoneKind::Hand));
    w.put(2, P1, World::at(ZoneKind::Hand));
    w.put(3, P1, World::at(ZoneKind::Battlefield));
    w.put(12, P2, World::at(ZoneKind::Graveyard));
    let known = w.put(12, P2, World::at(ZoneKind::Hand));
    w.k.add_known(&w.zones, known, P1).expect("add_known");
    let (hand, lib) = p2_hidden.split_at(3);
    let make_p2_hand = |w: &mut World| {
        for &d in hand {
            w.put(d, P2, World::at(ZoneKind::Hand));
        }
    };
    if !library_first {
        make_p2_hand(&mut w);
    }
    for &d in lib {
        w.put(d, P2, World::bottom(ZoneKind::Library));
    }
    for &d in p1_lib {
        w.put(d, P1, World::bottom(ZoneKind::Library));
    }
    if library_first {
        make_p2_hand(&mut w);
    }
    w
}

/// REQ-CORE-004 (non-interference): states that differ only in which hidden card sits at which
/// hidden slot or zone (and in the ObjectIds of hidden objects) give byte-identical JSON and
/// MessagePack views to a viewer who can identify none of those cards (P1 for P2's hidden
/// cards and its own library; the spectator).
#[test]
fn view_non_interference_of_hidden_cards() {
    let p1_lib = [4usize, 5, 6, 1];
    let p2_hidden = [7usize, 8, 9, 10, 11, 7, 8];
    let base = interference_world(&p1_lib, &p2_hidden, false);
    let enc = |w: &World, v: Viewer| {
        let view = w.view(v);
        (
            view.to_json().expect("json"),
            view.to_msgpack().expect("mp"),
        )
    };
    let want_p1 = enc(&base, Viewer::Player(P1));
    let want_sp = enc(&base, Viewer::Spectator);
    let mut g = Gen::new(0x5EED);
    for round in 0..30 {
        let mut a = p1_lib.to_vec();
        let mut b = p2_hidden.to_vec();
        for xs in [&mut a, &mut b] {
            for i in (1..xs.len()).rev() {
                let j = g.below(i + 1);
                xs.swap(i, j);
            }
        }
        let w = interference_world(&a, &b, round % 2 == 1);
        assert_clean(&w, "variant");
        assert_eq!(
            enc(&w, Viewer::Player(P1)),
            want_p1,
            "round {round}: P1 view"
        );
        assert_eq!(
            enc(&w, Viewer::Spectator),
            want_sp,
            "round {round}: spectator view"
        );
    }
}

/// REQ-CORE-004: the spectator is a viewer with no knowledge beyond public information:
/// viewerId null, no hand entry identified, no library knowledge, even when players know
/// cards in hands and libraries.
#[test]
fn view_spectator_has_public_information_only() {
    for seed in 0..20u64 {
        let mut paths = Paths::default();
        let w = random_world(seed, &mut paths);
        let s = jview(&w, Viewer::Spectator);
        assert!(s["viewerId"].is_null());
        for p in ["PLAYER_1", "PLAYER_2"] {
            for e in s["zones"]["hands"][p].as_array().expect("hand") {
                assert_eq!(e["hidden"], json!(true), "seed {seed}");
                assert!(e["cardDefId"].is_null());
            }
            assert!(is_empty_like(&s["zones"]["libraries"][p]["knownContents"]));
            assert!(is_empty_like(&s["zones"]["libraries"][p]["knownPositions"]));
        }
        let bad = check_all(
            &w.oracle(Viewer::Spectator),
            &w.view(Viewer::Spectator),
            &omni_json(&w.omni()),
        );
        assert!(bad.is_empty(), "seed {seed}: {bad:#?}");
    }
}

/// REQ-CORE-004: for random worlds, every viewer's view matches `Knowledge` exactly: identity
/// fields appear iff `can_identify`, hidden ObjectIds never appear, counts are true, library
/// knowledge is sorted set knowledge and own known positions only; the omniscient state lists
/// every object with its true cardDefId.
#[test]
fn view_projection_matches_knowledge_on_random_worlds() {
    let mut paths = Paths::default();
    for seed in 1000..1060u64 {
        let w = random_world(seed, &mut paths);
        let omni = omni_json(&w.omni());
        let listed = omni_objects(&omni);
        assert_eq!(
            listed.len(),
            w.zones.all_object_ids().len(),
            "seed {seed}: the omniscient state lists every object"
        );
        for (_, _, e) in &listed {
            let id =
                ObjectId::new(parse_id(e["objectId"].as_str().expect("id"), "OBJ_").expect("n"));
            let card = w.zones.object(id).expect("object").card;
            assert_eq!(e["cardDefId"], json!(w.defs[&card].card_def_id));
        }
        for v in w.viewers() {
            let bad = check_all(&w.oracle(v), &w.view(v), &omni);
            assert!(bad.is_empty(), "seed {seed} {v:?}: {bad:#?}");
        }
    }
}
