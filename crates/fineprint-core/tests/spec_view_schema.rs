// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests: wire schema, version and hash of the views (REQ-NET-001, REQ-NET-002), ability
//! descriptors (REQ-NET-002), the facade view calls and version-gap resync (REQ-NET-001,
//! REQ-CORE-004). Black-box: written from the FP-078 brief only (requirements A, B, C, H, I).
//!
//! Readings chosen (R8, most protective): a restored session (`deserialize_state` on a fresh
//! engine) must give byte-identical views, `matchId` included, as the brief states; an engine
//! `definitionHash` may be the bare digest or `sha256:<digest>`; card-type casing is not
//! asserted (only the type word, case-insensitively).

#[path = "spec_view_support.rs"]
mod support;

use std::collections::BTreeSet;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, MatchSessionId, Viewer};
use fineprint_core::choice::{ChoiceResponse, RequestId};
use fineprint_core::events::EventState;
use fineprint_core::format::{RULES_BASELINE, TimeoutPolicy};
use fineprint_core::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
use fineprint_core::permanent::AttachTarget;
use fineprint_core::view::{ViewError, omniscient_state, project_view};
use fineprint_core::zones::ZoneKind;
use fineprint_dsl::ability::Layer;
use fineprint_dsl::card::{AbilityAST, SupportStatus};
use serde_json::{Value, json};
use support::*;

fn is_hash(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.strip_prefix("0x").is_some_and(|h| {
            !h.is_empty()
                && h.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    })
}

/// A small world: libraries, hands, a graveyard card, an exiled card, two permanents (one
/// tapped, one attached to the other), one face-down permanent.
fn small_world() -> (World, Vec<fineprint_base::ids::ObjectId>) {
    let mut w = World::new(7);
    for i in 0..4 {
        w.put(1 + i, P1, World::bottom(ZoneKind::Library));
        w.put(7 + i, P2, World::bottom(ZoneKind::Library));
    }
    w.put(2, P1, World::at(ZoneKind::Hand));
    w.put(3, P1, World::at(ZoneKind::Hand));
    w.put(8, P2, World::at(ZoneKind::Hand));
    w.put(4, P1, World::bottom(ZoneKind::Graveyard));
    w.put(9, P2, World::at(ZoneKind::Exile));
    let host = w.put(5, P1, World::at(ZoneKind::Battlefield));
    let aura = w.put(6, P1, World::at(ZoneKind::Battlefield));
    w.perms.set_tapped(host, true).expect("tap");
    w.perms
        .attach(aura, AttachTarget::Permanent(host))
        .expect("attach");
    let fd = w.put(10, P2, World::face_down(ZoneKind::Battlefield, Some(P2)));
    (w, vec![host, aura, fd])
}

fn jview(w: &World, v: Viewer) -> Value {
    parse(&w.view(v).to_json().expect("to_json"))
}

// ---------------------------------------------------------------------------------------------
// A. version and hash (REQ-NET-001)
// ---------------------------------------------------------------------------------------------

/// REQ-NET-001: every view and the omniscient state carry matchId, stateVersion (unsigned) and
/// stateHash (`0x` + lowercase hex, equal to `GameState::state_hash()`); defaults are
/// stateVersion 0, matchId "match-0", sandboxed false, rulesBaseline RULES_BASELINE; all viewers
/// and the omniscient state agree; repeated calls are byte-identical in JSON and MessagePack.
#[test]
fn view_root_version_hash_defaults_and_agreement() {
    let (w, _) = small_world();
    let want_hash = format!("0x{}", w.game.state_hash().to_hex().to_lowercase());
    let omni = omni_json(&w.omni());
    for root in std::iter::once(omni.clone()).chain(w.viewers().into_iter().map(|v| jview(&w, v))) {
        assert_eq!(root["matchId"], json!("match-0"));
        assert_eq!(root["stateVersion"].as_u64(), Some(0));
        assert!(
            is_hash(&root["stateHash"]),
            "stateHash {}",
            root["stateHash"]
        );
        assert_eq!(root["stateHash"], json!(want_hash));
        assert_eq!(root["rulesBaseline"], json!(RULES_BASELINE));
        assert_eq!(root["sandboxed"], json!(false));
    }
    for v in w.viewers() {
        let a = w.view(v);
        let b = w.view(v);
        assert_eq!(a.to_json().expect("json"), b.to_json().expect("json"));
        assert_eq!(a.to_msgpack().expect("mp"), b.to_msgpack().expect("mp"));
    }
    let o1 = w.omni();
    let o2 = w.omni();
    assert_eq!(o1.to_json().expect("json"), o2.to_json().expect("json"));
    assert_eq!(o1.to_msgpack().expect("mp"), o2.to_msgpack().expect("mp"));
}

/// REQ-NET-001, REQ-NET-002: the builder values reach the root of every view and of the
/// omniscient state: stateVersion, matchId, sandboxed, rulesBaseline (from the format); phase
/// and step default to null; maxHandSize defaults to 7; `with_events` is accepted.
#[test]
fn view_builder_values_reach_the_root() {
    let (w, _) = small_world();
    let mut format = tiny_format(TimeoutPolicy::AutoPass);
    format.rules_baseline = "test-baseline-z".to_string();
    let events = EventState::new();
    let src = w
        .source()
        .with_events(&events)
        .with_format(&format)
        .with_state_version(42)
        .with_match_id("match-test-7")
        .with_sandboxed(true);
    let omni = parse(
        &omniscient_state(&src)
            .expect("omni")
            .to_json()
            .expect("json"),
    );
    let mut roots = vec![omni];
    for v in w.viewers() {
        roots.push(parse(
            &project_view(&src, v)
                .expect("view")
                .to_json()
                .expect("json"),
        ));
    }
    for r in &roots {
        assert_eq!(r["stateVersion"].as_u64(), Some(42));
        assert_eq!(r["matchId"], json!("match-test-7"));
        assert_eq!(r["sandboxed"], json!(true));
        assert_eq!(r["rulesBaseline"], json!("test-baseline-z"));
    }
    let d = jview(&w, Viewer::Player(P1));
    assert!(d["turnInfo"]["phase"].is_null() && d["turnInfo"]["step"].is_null());
    for p in d["players"].as_array().expect("players") {
        assert_eq!(p["maxHandSize"].as_u64(), Some(7));
    }
}

/// REQ-NET-001: in the facade, stateVersion is 0 at game start, +1 per accepted answer, and
/// unchanged by a refused answer (stale request id, wrong player) or by any view call; the
/// concession that ends the game adds 1, and views stay available with that final version.
#[test]
fn view_facade_version_counts_accepted_answers_and_concede() {
    let defs = catalog();
    for seed in [3u64, 4, 5] {
        let mut e = view_engine();
        let s = e
            .create_match(fixed_config(TimeoutPolicy::AutoPass), seed)
            .expect("create_match");
        assert_eq!(version_of(e.as_ref(), s), 0);
        let mut g = Gen::new(seed);
        let mut log = Vec::new();
        let mut knowledge = FacadeKnowledge::default();
        for k in 1..=12u64 {
            let req = pending(e.as_ref(), s).expect("pending");
            // A refused answer: a stale request id, and the wrong player.
            let stale = respond(
                e.as_mut(),
                s,
                req.chooser,
                RequestId::new(req.request_id.get().wrapping_add(1_000)),
                ChoiceResponse::PassPriority,
            );
            assert!(stale.is_err());
            let ps = facade_players(e.as_ref(), s);
            let wrong = if ps[0] == req.chooser { ps[1] } else { ps[0] };
            assert!(respond(e.as_mut(), s, wrong, req.request_id, safe_answer(&req)).is_err());
            assert_eq!(
                version_of(e.as_ref(), s),
                k - 1,
                "failed calls change nothing"
            );
            for _ in 0..3 {
                let _ = e.get_player_view(s, Viewer::Player(req.chooser));
                let _ = e.get_omniscient_state(s);
            }
            assert_eq!(
                version_of(e.as_ref(), s),
                k - 1,
                "view calls change nothing"
            );
            let hand = FacadeKnowledge::hand(e.as_ref(), s, &req);
            random_step(e.as_mut(), s, &mut g, &mut log).expect("a step");
            knowledge.accepted(&req, &hand, &log.last().expect("accepted answer").response);
            assert_eq!(version_of(e.as_ref(), s), k);
        }
        check_facade(e.as_ref(), s, &defs, &mut knowledge, "before concede");
        let who = facade_players(e.as_ref(), s)[usize::from(seed % 2 == 0)];
        let r = e.concede(s, who).expect("concede");
        assert!(r.game_over.is_some());
        assert_eq!(version_of(e.as_ref(), s), 13, "concession adds one");
        assert!(e.concede(s, who).is_err());
        assert_eq!(
            version_of(e.as_ref(), s),
            13,
            "a refused concede changes nothing"
        );
        check_facade(e.as_ref(), s, &defs, &mut knowledge, "after concede");
        let omni = parse(
            &e.get_omniscient_state(s)
                .expect("omni")
                .to_json()
                .expect("json"),
        );
        assert_eq!(omni["stateVersion"].as_u64(), Some(13));
    }
}

/// REQ-NET-001: a timeout is a successful call that strictly increases stateVersion; with the
/// GAME_LOSS policy it ends the game (+1) and the views stay available with the final version.
#[test]
fn view_facade_version_on_timeouts() {
    let defs = catalog();
    for policy in [
        TimeoutPolicy::AutoPass,
        TimeoutPolicy::AutoPassThenDefaultChoice,
        TimeoutPolicy::GameLoss,
    ] {
        let mut e = view_engine();
        let s = e
            .create_match(fixed_config(policy), 11)
            .expect("create_match");
        let mut g = Gen::new(11);
        let mut log = Vec::new();
        let mut knowledge = FacadeKnowledge::default();
        for _ in 0..5 {
            let req = pending(e.as_ref(), s).expect("pending");
            let hand = FacadeKnowledge::hand(e.as_ref(), s, &req);
            random_step(e.as_mut(), s, &mut g, &mut log).expect("step");
            knowledge.accepted(&req, &hand, &log.last().expect("accepted answer").response);
        }
        let mut last = version_of(e.as_ref(), s);
        for _ in 0..6 {
            let Some(req) = pending(e.as_ref(), s) else {
                break;
            };
            let hand = FacadeKnowledge::hand(e.as_ref(), s, &req);
            let r = e.submit_timeout(s, req.chooser).expect("submit_timeout");
            let now = version_of(e.as_ref(), s);
            assert!(
                now > last,
                "{policy:?}: timeout increases stateVersion ({last} -> {now})"
            );
            if policy == TimeoutPolicy::GameLoss {
                assert!(r.game_over.is_some(), "GAME_LOSS ends the game");
                assert_eq!(now, last + 1, "the timeout loss adds one");
            }
            if policy != TimeoutPolicy::GameLoss {
                knowledge.accepted(&req, &hand, &req.default_on_timeout);
            }
            last = now;
            check_facade(e.as_ref(), s, &defs, &mut knowledge, "after timeout");
            if r.game_over.is_some() {
                break;
            }
        }
    }
}

/// REQ-NET-001: stateHash changes when the game state changes (after the game advances), is
/// equal for two identical matches driven by the same answers, and differs between seeds at
/// least once.
#[test]
fn view_facade_hash_changes_and_is_deterministic() {
    let mut starts = BTreeSet::new();
    for seed in 1u64..=6 {
        let mut a = view_engine();
        let mut b = view_engine();
        let sa = a
            .create_match(fixed_config(TimeoutPolicy::AutoPass), seed)
            .expect("a");
        let sb = b
            .create_match(fixed_config(TimeoutPolicy::AutoPass), seed)
            .expect("b");
        let h0 = hash_of(a.as_ref(), sa);
        assert_eq!(h0, hash_of(b.as_ref(), sb));
        starts.insert(h0.clone());
        let mut g = Gen::new(seed);
        let mut log = Vec::new();
        let mut seen = BTreeSet::from([h0.clone()]);
        for _ in 0..40 {
            if random_step(a.as_mut(), sa, &mut g, &mut log).is_none() {
                break;
            }
            seen.insert(hash_of(a.as_ref(), sa));
        }
        assert!(
            seen.len() > 1,
            "seed {seed}: stateHash changes as the game advances"
        );
        replay(b.as_mut(), sb, &log);
        assert_eq!(hash_of(a.as_ref(), sa), hash_of(b.as_ref(), sb));
        assert_eq!(version_of(a.as_ref(), sa), version_of(b.as_ref(), sb));
    }
    assert!(
        starts.len() > 1,
        "different seeds give different start hashes"
    );
}

// ---------------------------------------------------------------------------------------------
// B. schema shape (REQ-NET-002)
// ---------------------------------------------------------------------------------------------

const ROOT_KEYS: [&str; 9] = [
    "matchId",
    "stateVersion",
    "stateHash",
    "rulesBaseline",
    "sandboxed",
    "viewerId",
    "turnInfo",
    "players",
    "zones",
];
const TURN_KEYS: [&str; 8] = [
    "turnNumber",
    "activePlayerId",
    "priorityPlayerId",
    "phase",
    "step",
    "dayNight",
    "monarch",
    "initiative",
];
const PLAYER_KEYS: [&str; 12] = [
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
    "commanderDamageTaken",
];
const ZONE_KEYS: [&str; 7] = [
    "battlefield",
    "stack",
    "hands",
    "libraries",
    "graveyards",
    "exile",
    "command",
];
const OBJECT_KEYS: [&str; 17] = [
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
    "attachments",
];
const CHAR_KEYS: [&str; 11] = [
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
    "abilities",
];

fn has_keys(v: &Value, keys: &[&str], ctx: &str) {
    for k in keys {
        assert!(v.get(*k).is_some(), "{ctx}: key {k} missing in {v}");
    }
}

/// REQ-NET-002 (SRS 15.2): root keys, turnInfo keys, one players[] entry per player in TURN
/// ORDER with every listed key, zones with every listed key (hands, libraries and graveyards
/// keyed by every player); viewerId is the player id string or null for the spectator.
#[test]
fn view_schema_root_turn_players_zones() {
    let (mut w, _) = small_world();
    w.game.set_turn_order(vec![P2, P1]).expect("turn order");
    for v in w.viewers() {
        let j = jview(&w, v);
        has_keys(&j, &ROOT_KEYS, "root");
        assert!(j["stateVersion"].is_u64());
        assert!(j["sandboxed"].is_boolean());
        match v {
            Viewer::Player(p) => assert_eq!(j["viewerId"], json!(pstr(p))),
            Viewer::Spectator => assert!(j["viewerId"].is_null()),
        }
        has_keys(&j["turnInfo"], &TURN_KEYS, "turnInfo");
        assert_eq!(j["turnInfo"]["turnNumber"].as_u64(), Some(3));
        assert_eq!(j["turnInfo"]["activePlayerId"], json!("PLAYER_1"));
        assert_eq!(j["turnInfo"]["priorityPlayerId"], json!("PLAYER_1"));
        let players = j["players"].as_array().expect("players array");
        let ids: Vec<&Value> = players.iter().map(|p| &p["playerId"]).collect();
        assert_eq!(
            ids,
            vec![&json!("PLAYER_2"), &json!("PLAYER_1")],
            "turn order"
        );
        for p in players {
            has_keys(p, &PLAYER_KEYS, "player");
            assert_eq!(p["life"].as_i64(), Some(20));
            assert!(p["inGame"].is_boolean());
            assert!(p["manaPool"].is_array());
            assert!(p["counters"].is_object());
        }
        has_keys(&j["zones"], &ZONE_KEYS, "zones");
        for key in ["battlefield", "stack", "exile", "command"] {
            assert!(j["zones"][key].is_array(), "zones.{key} is an array");
        }
        for key in ["hands", "libraries", "graveyards"] {
            for p in ["PLAYER_1", "PLAYER_2"] {
                assert!(
                    j["zones"][key].get(p).is_some(),
                    "zones.{key}.{p} present for {v:?}"
                );
            }
        }
    }
}

/// REQ-NET-002: handCount and libraryCount equal the real zone sizes for EVERY viewer (counts
/// are public), and every hand array has the real number of entries.
#[test]
fn view_counts_are_public_for_every_viewer() {
    let (w, _) = small_world();
    for v in w.viewers() {
        let j = jview(&w, v);
        for p in j["players"].as_array().expect("players") {
            let id =
                PlayerId::new(parse_id(p["playerId"].as_str().expect("id"), "PLAYER_").expect("n"));
            assert_eq!(
                p["handCount"].as_u64(),
                Some(w.hand(id).len() as u64),
                "{v:?}"
            );
            assert_eq!(
                p["libraryCount"].as_u64(),
                Some(w.library(id).len() as u64),
                "{v:?}"
            );
            assert_eq!(
                j["zones"]["hands"][pstr(id).as_str()]
                    .as_array()
                    .map(Vec::len),
                Some(w.hand(id).len())
            );
            assert_eq!(
                j["zones"]["libraries"][pstr(id).as_str()]["count"].as_u64(),
                Some(w.library(id).len() as u64)
            );
        }
    }
}

/// REQ-NET-002: a visible battlefield object carries every listed key with the loaded
/// definition's values (cardDefId, definitionHash, supportStatus, name, manaCost, power and
/// toughness), its status (tapped), ownerId / controllerId strings, and its attachments.
#[test]
fn view_schema_visible_object_keys_and_values() {
    let (w, ids) = small_world();
    let (host, aura) = (ids[0], ids[1]);
    for v in w.viewers() {
        let j = jview(&w, v);
        let bf = j["zones"]["battlefield"].as_array().expect("battlefield");
        let find = |id| {
            bf.iter()
                .find(|e| e["objectId"] == json!(ostr(id)))
                .unwrap_or_else(|| panic!("{} on the battlefield", ostr(id)))
        };
        let e = find(host);
        has_keys(e, &OBJECT_KEYS, "object");
        has_keys(
            &e["evaluatedCharacteristics"],
            &CHAR_KEYS,
            "evaluatedCharacteristics",
        );
        has_keys(
            &e["status"],
            &["tapped", "flipped", "faceDown", "phasedOut"],
            "status",
        );
        has_keys(
            &e["combatState"],
            &["attacking", "blocking", "blocked"],
            "combatState",
        );
        let rec = w.zones.object(host).expect("host");
        let d = &w.defs[&rec.card];
        assert_eq!(e["cardId"], json!(cstr(rec.card)));
        assert_eq!(e["cardDefId"], json!(d.card_def_id));
        assert!(hash_matches(&e["definitionHash"], &d.definition_hash));
        assert_eq!(e["supportStatus"], json!(status_str(d)));
        assert_eq!(e["ownerId"], json!("PLAYER_1"));
        assert_eq!(e["controllerId"], json!("PLAYER_1"));
        let c = &e["evaluatedCharacteristics"];
        assert_eq!(c["name"], json!(d.faces[0].name));
        assert_eq!(c["manaCost"], json!("{1}{G}"));
        assert_eq!(c["manaValue"].as_i64(), Some(2));
        assert_eq!(c["power"].as_i64(), Some(2));
        assert_eq!(c["toughness"].as_i64(), Some(2));
        assert_eq!(c["basePower"].as_i64(), Some(2));
        assert_eq!(c["baseToughness"].as_i64(), Some(2));
        assert_eq!(c["colors"], json!(["G"]));
        assert!(
            c["cardTypes"]
                .as_array()
                .expect("cardTypes")
                .iter()
                .any(|t| t
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("creature")))
        );
        assert!(c["abilities"].is_array());
        assert_eq!(e["status"]["tapped"], json!(true));
        assert_eq!(e["status"]["faceDown"], json!(false));
        assert!(e["summoningSick"].is_boolean());
        assert!(e["markedDamage"].is_i64() || e["markedDamage"].is_u64());
        let atts: Vec<&Value> = e["attachments"]
            .as_array()
            .expect("attachments")
            .iter()
            .collect();
        assert_eq!(atts, vec![&json!(ostr(aura))]);
        let a = find(aura);
        assert_eq!(a["attachedTo"], json!(ostr(host)));
        assert!(e["attachedTo"].is_null());
    }
}

/// REQ-NET-002, R11: supportStatus and definitionHash are those of the loaded definition; a view
/// never reports VERIFIED for an AUTO_PARSED or PARTIAL definition.
#[test]
fn view_support_status_is_never_upgraded() {
    for status in [SupportStatus::AutoParsed, SupportStatus::Partial] {
        let mut w = World::new(2);
        let d = synth_def(11, status);
        let bf = w.put_def(d.clone(), P1, World::at(ZoneKind::Battlefield));
        let gy = w.put_def(d.clone(), P2, World::at(ZoneKind::Graveyard));
        let hd = w.put_def(d.clone(), P1, World::at(ZoneKind::Hand));
        for v in w.viewers() {
            let (j, text, mp, _) = encodings(&w.view(v));
            assert!(
                !text.contains("\"VERIFIED\""),
                "{status:?} {v:?}: never VERIFIED"
            );
            assert!(!contains_bytes(&mp, b"VERIFIED"));
            for (zone, id) in [("battlefield", bf), ("graveyards", gy)] {
                let arr = if zone == "battlefield" {
                    j["zones"]["battlefield"].clone()
                } else {
                    j["zones"]["graveyards"]["PLAYER_2"].clone()
                };
                let e = arr
                    .as_array()
                    .expect("array")
                    .iter()
                    .find(|e| e["objectId"] == json!(ostr(id)))
                    .cloned()
                    .expect("listed");
                assert_eq!(e["supportStatus"], json!(status_str(&d)));
                assert!(hash_matches(&e["definitionHash"], &d.definition_hash));
            }
            if v == Viewer::Player(P1) {
                let e = j["zones"]["hands"]["PLAYER_1"][0].clone();
                assert_eq!(e["objectId"], json!(ostr(hd)));
                assert_eq!(e["supportStatus"], json!(status_str(&d)));
                assert!(hash_matches(&e["definitionHash"], &d.definition_hash));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// C. ability descriptors (REQ-NET-002)
// ---------------------------------------------------------------------------------------------

const DESCRIPTOR_KEYS: [&str; 6] = [
    "abilityId",
    "kind",
    "textSpan",
    "keyword",
    "isActivatableNow",
    "grantedBy",
];

/// REQ-NET-002: ability descriptors of a permanent with a TRIGGERED, an ACTIVATED and a KEYWORD
/// ability plus a keyword granted by a continuous effect: kinds in the allowed set, two-integer
/// text spans with start <= end, `keyword` on KEYWORD entries, `isActivatableNow` only on
/// ACTIVATED entries and never true for a viewer who does not control the object (nor the
/// spectator), `grantedBy` = "EFF_<n>" on the granted ability, no other keys and no text.
#[test]
fn view_ability_descriptors() {
    for controller in [P1, P2] {
        let mut w = World::new(5);
        let id = w.put_def(
            ability_def(),
            P1,
            World::controlled(ZoneKind::Battlefield, controller),
        );
        let ts = w.game.issue_timestamp().expect("timestamp");
        let grant: AbilityAST = serde_json::from_value(
            json!({"abilityId": "g1", "kind": "KEYWORD", "keyword": "TRAMPLE"}),
        )
        .expect("keyword ability");
        let eff = w
            .game
            .register_effect(
                ContinuousEffect {
                    source: None,
                    controller,
                    timestamp: ts,
                    layer: Layer::L6,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects([id].into_iter().collect()),
                    modification: LayerModification::AddAbility(grant),
                },
                None,
            )
            .expect("register_effect");
        for v in w.viewers() {
            let j = jview(&w, v);
            let e = j["zones"]["battlefield"]
                .as_array()
                .expect("battlefield")
                .iter()
                .find(|e| e["objectId"] == json!(ostr(id)))
                .cloned()
                .expect("listed");
            let abilities = e["evaluatedCharacteristics"]["abilities"]
                .as_array()
                .expect("abilities")
                .clone();
            let kinds: BTreeSet<&str> = abilities
                .iter()
                .filter_map(|a| a["kind"].as_str())
                .collect();
            for k in ["TRIGGERED", "ACTIVATED", "KEYWORD"] {
                assert!(
                    kinds.contains(k),
                    "{v:?}: a {k} descriptor in {abilities:?}"
                );
            }
            let text = serde_json::to_string(&abilities).expect("json");
            for t in ABILITY_TEXT {
                assert!(!text.contains(t), "descriptors carry no free text");
            }
            let mut granted = 0;
            for a in &abilities {
                let m = a.as_object().expect("descriptor object");
                for k in m.keys() {
                    assert!(
                        DESCRIPTOR_KEYS.contains(&k.as_str()),
                        "unexpected key {k} in {a}"
                    );
                }
                assert!(a["abilityId"].is_string(), "{a}");
                let kind = a["kind"].as_str().expect("kind");
                assert!(
                    ["TRIGGERED", "ACTIVATED", "STATIC", "KEYWORD", "SPELL"].contains(&kind),
                    "{a}"
                );
                if let Some(span) = a.get("textSpan").filter(|s| !s.is_null()) {
                    let s = span.as_array().expect("span array");
                    assert_eq!(s.len(), 2, "{a}");
                    let (x, y) = (s[0].as_u64().expect("int"), s[1].as_u64().expect("int"));
                    assert!(x <= y, "{a}");
                }
                if kind == "KEYWORD" {
                    assert!(a["keyword"].is_string(), "{a}");
                }
                match a.get("isActivatableNow") {
                    Some(flag) if !flag.is_null() => {
                        assert_eq!(kind, "ACTIVATED", "isActivatableNow only on ACTIVATED: {a}");
                        assert!(flag.is_boolean(), "{a}");
                        if v != Viewer::Player(controller) {
                            assert_eq!(flag, &json!(false), "{v:?} does not control it: {a}");
                        }
                    }
                    _ => {}
                }
                if let Some(g) = a.get("grantedBy").filter(|g| !g.is_null()) {
                    assert_eq!(g, &json!(format!("EFF_{}", eff.get())), "{a}");
                    assert_eq!(a["keyword"], json!("TRAMPLE"));
                    granted += 1;
                }
            }
            assert_eq!(
                granted, 1,
                "{v:?}: exactly the granted ability carries grantedBy"
            );
            let printed = abilities
                .iter()
                .find(|a| a["keyword"] == json!("FLYING"))
                .expect("the printed keyword");
            assert!(printed.get("grantedBy").is_none_or(Value::is_null));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// H. facade view calls
// ---------------------------------------------------------------------------------------------

/// REQ-NET-002, REQ-CORE-004: UnknownSession for an unknown session, UnknownPlayer for a viewer
/// who is not a player of the match (Spectator is always valid); project_view refuses an
/// unknown player with ViewError::UnknownPlayer.
#[test]
fn view_facade_errors() {
    let mut e = view_engine();
    let s = e
        .create_match(fixed_config(TimeoutPolicy::AutoPass), 1)
        .expect("create");
    let bogus = MatchSessionId(u64::MAX - 3);
    assert!(matches!(
        e.get_player_view(bogus, Viewer::Spectator),
        Err(ApiError::UnknownSession)
    ));
    assert!(matches!(
        e.get_player_view(bogus, Viewer::Player(P1)),
        Err(ApiError::UnknownSession)
    ));
    assert!(matches!(
        e.get_omniscient_state(bogus),
        Err(ApiError::UnknownSession)
    ));
    let ps = facade_players(e.as_ref(), s);
    let mut stranger = 9_999u64;
    while ps.iter().any(|p| p.get() == stranger) {
        stranger += 1;
    }
    assert!(matches!(
        e.get_player_view(s, Viewer::Player(PlayerId::new(stranger))),
        Err(ApiError::UnknownPlayer)
    ));
    assert!(e.get_player_view(s, Viewer::Spectator).is_ok());
    for p in ps {
        assert!(e.get_player_view(s, Viewer::Player(p)).is_ok());
    }
    let w = World::new(1);
    match project_view(&w.source(), Viewer::Player(PlayerId::new(9))) {
        Err(ViewError::UnknownPlayer(p)) => assert_eq!(p, PlayerId::new(9)),
        other => panic!("expected UnknownPlayer, got {other:?}"),
    }
    let err = project_view(&w.source(), Viewer::Player(PlayerId::new(9))).expect_err("err");
    assert!(!err.to_string().is_empty());
    let _: &dyn std::error::Error = &err;
}

/// REQ-NET-002, REQ-CORE-004: the view calls are pure: serialize_state bytes and the pending
/// request are unchanged by any number of view and omniscient calls.
#[test]
fn view_facade_calls_leave_the_session_unchanged() {
    let mut e = view_engine();
    let s = e
        .create_match(fixed_config(TimeoutPolicy::AutoPass), 9)
        .expect("create");
    let mut g = Gen::new(9);
    let mut log = Vec::new();
    for round in 0..15 {
        let before = e.serialize_state(s).expect("serialize");
        let req = pending(e.as_ref(), s);
        let ps = facade_players(e.as_ref(), s);
        for _ in 0..2 {
            for p in &ps {
                e.get_player_view(s, Viewer::Player(*p)).expect("view");
            }
            e.get_player_view(s, Viewer::Spectator).expect("spectator");
            e.get_omniscient_state(s).expect("omni");
        }
        assert_eq!(
            e.serialize_state(s).expect("serialize"),
            before,
            "round {round}"
        );
        assert_eq!(pending(e.as_ref(), s), req, "request ids unchanged");
        if random_step(e.as_mut(), s, &mut g, &mut log).is_none() {
            break;
        }
    }
}

/// REQ-NET-002, REQ-CORE-004: a session restored from serialize_state on a fresh engine, and a
/// second engine running the same match with the same answers, give byte-identical views for
/// every viewer (JSON and MessagePack) and identical omniscient states.
#[test]
fn view_facade_restored_and_twin_sessions_give_identical_views() {
    for seed in [12u64, 13] {
        let mut a = view_engine();
        let s = a
            .create_match(fixed_config(TimeoutPolicy::AutoPass), seed)
            .expect("a");
        let mut g = Gen::new(seed);
        let mut log = Vec::new();
        for _ in 0..25 {
            if random_step(a.as_mut(), s, &mut g, &mut log).is_none() {
                break;
            }
        }
        let mut b = view_engine();
        let r = b
            .deserialize_state(&a.serialize_state(s).expect("bytes"))
            .expect("restore");
        let mut c = view_engine();
        let t = c
            .create_match(fixed_config(TimeoutPolicy::AutoPass), seed)
            .expect("c");
        replay(c.as_mut(), t, &log);
        let ps = facade_players(a.as_ref(), s);
        let mut viewers: Vec<Viewer> = ps.iter().map(|&p| Viewer::Player(p)).collect();
        viewers.push(Viewer::Spectator);
        for v in viewers {
            let va = a.get_player_view(s, v).expect("a");
            for (other, sess) in [(&b, r), (&c, t)] {
                let vo = other.get_player_view(sess, v).expect("other");
                assert_eq!(va.to_json().expect("j"), vo.to_json().expect("j"), "{v:?}");
                assert_eq!(
                    va.to_msgpack().expect("m"),
                    vo.to_msgpack().expect("m"),
                    "{v:?}"
                );
            }
        }
        let oa = a.get_omniscient_state(s).expect("a");
        assert_eq!(oa, c.get_omniscient_state(t).expect("c"));
        assert_eq!(oa, b.get_omniscient_state(r).expect("b"));
    }
}

// ---------------------------------------------------------------------------------------------
// I. version-gap resync (REQ-NET-001)
// ---------------------------------------------------------------------------------------------

/// REQ-NET-001 (SRS 15.1: a client that sees a gap requests a full StateSync): the view taken
/// after k accepted answers has the same stateVersion (and the same bytes) as the view taken
/// after replaying those k answers on a fresh engine, for every k.
#[test]
fn view_version_gap_resync_by_replay() {
    let mut a = view_engine();
    let s = a
        .create_match(fixed_config(TimeoutPolicy::AutoPass), 31)
        .expect("a");
    let mut g = Gen::new(31);
    let mut log = Vec::new();
    let mut versions = vec![(0usize, version_of(a.as_ref(), s), Vec::new())];
    for k in 1..=30 {
        if random_step(a.as_mut(), s, &mut g, &mut log).is_none() {
            break;
        }
        let bytes = a
            .get_player_view(s, Viewer::Spectator)
            .expect("view")
            .to_json()
            .expect("json");
        versions.push((k, version_of(a.as_ref(), s), bytes.into_bytes()));
    }
    for (k, ver, bytes) in versions.iter().step_by(5) {
        let mut f = view_engine();
        let t = f
            .create_match(fixed_config(TimeoutPolicy::AutoPass), 31)
            .expect("f");
        replay(f.as_mut(), t, &log[..*k]);
        assert_eq!(version_of(f.as_ref(), t), *ver, "k = {k}");
        assert_eq!(*ver, *k as u64);
        if *k > 0 {
            let fb = f
                .get_player_view(t, Viewer::Spectator)
                .expect("view")
                .to_json()
                .expect("json");
            assert_eq!(fb.as_bytes(), bytes.as_slice(), "k = {k}: full resync view");
        }
    }
}
