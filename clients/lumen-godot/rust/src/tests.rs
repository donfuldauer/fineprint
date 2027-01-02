// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The match host without Godot: privacy, take-backs, shared devices, and the same game as the
//! web version. They need `shared/data`, which `node tools/sync.mjs` fills.

use crate::{
    ahead::{Ahead, Durable, Host},
    bot::Difficulty,
    host::{
        Frame, MatchHost, MatchRequest, Mode, Preferences, Reply, Request, Seat, beside, free_tap,
        list, mana, pace, same_triggers,
    },
};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/data/lumen");

fn read(extension: &str) -> Vec<u8> {
    let path = format!("{DATA}.{extension}");
    fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}. Run node tools/sync.mjs first."))
}
/// A file that `npm run data` in clients/lumen makes for tests alone.
fn test_file(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/../../lumen/tests/data/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}
fn pack() -> Value {
    serde_json::from_slice(&read("json")).unwrap()
}
fn deck(pack: &Value, i: usize) -> Value {
    pack["decks"][i]["deck"].clone()
}
fn duel(humans: [bool; 2]) -> MatchRequest {
    let pack = pack();
    MatchRequest {
        format: "core-duel".into(),
        seed: 11,
        decks: vec![deck(&pack, 0), deck(&pack, 1)],
        seats: humans.map(seat).to_vec(),
        first: None,
        preferences: Preferences::default(),
    }
}
fn seat(human: bool) -> Seat {
    Seat {
        human,
        difficulty: Difficulty::Adept,
    }
}
fn host() -> MatchHost {
    let mut host = MatchHost::new(Arc::default());
    host.load(&read("fpdb")).unwrap();
    // Frames must not depend on the speed of the machine.
    host.budget = Duration::MAX;
    host
}
fn start(request: MatchRequest) -> (MatchHost, Frame) {
    let mut host = host();
    let frame = host.create(request).unwrap();
    let now = settle(&mut host, frame);
    (host, now)
}
/// Plays automatic moments until somebody must act.
fn settle(host: &mut MatchHost, mut frame: Frame) -> Frame {
    while frame.mode == Mode::Auto {
        frame = host.next().unwrap();
    }
    frame
}
/// Cards of a hand whose face the frame shows.
fn open(frame: &Frame, seat: &str) -> usize {
    list(&frame.view["zones"]["hands"][seat])
        .iter()
        .filter(|c| c["cardDefId"].is_string())
        .count()
}
fn keep() -> Value {
    json!({ "keepHand": { "bottom": [] } })
}
/// Something legal for any request, without a plan.
fn simple(q: &Value) -> Value {
    match q["choiceType"].as_str() {
        Some("MULLIGAN_DECISION") => keep(),
        Some("PRIORITY_ACTION") => json!("passPriority"),
        Some("SELECT_OBJECTS_FROM_ZONE") => {
            let min = usize::try_from(q["min"].as_u64().unwrap()).unwrap();
            json!({ "submitObjectSelection": { "objects": list(&q["payload"]["candidates"])[..min] } })
        }
        _ => q["defaultOnTimeout"].clone(),
    }
}
/// A land, else a spell, else a pass.
fn eager(q: &Value) -> Value {
    let find = |key: &str| {
        list(&q["payload"]["actions"])
            .iter()
            .find(|a| a.get(key).is_some())
            .cloned()
    };
    find("playLand")
        .or_else(|| find("initiateCast"))
        .unwrap_or_else(|| simple(q))
}

#[test]
fn a_player_sees_only_their_own_hand() {
    let (_, now) = start(duel([true, false]));
    assert_eq!(now.mode, Mode::Human);
    assert_eq!(open(&now, "PLAYER_1"), 7);
    assert_eq!(open(&now, "PLAYER_2"), 0);
}

#[test]
fn a_shared_device_hides_every_hand_until_its_owner_confirms() {
    let closed = |frame: &Frame| {
        assert_eq!(frame.mode, Mode::Handoff);
        assert!(frame.pending.is_null() && frame.advice.is_null());
        assert_eq!(open(frame, "PLAYER_1") + open(frame, "PLAYER_2"), 0);
    };
    let (mut host, pass) = start(duel([true, true]));
    closed(&pass);
    let nothing =
        json!({ "legal": false, "failures": [], "redacted": false, "invalidChoice": false });
    assert_eq!(host.legal(keep()).unwrap(), nothing);
    assert!(host.answer(keep()).is_err());
    let shown = host.reveal().unwrap();
    assert_eq!(shown.mode, Mode::Human);
    let own = shown.chooser.clone().unwrap();
    let other = if own == "PLAYER_1" {
        "PLAYER_2"
    } else {
        "PLAYER_1"
    };
    assert_eq!((open(&shown, &own), open(&shown, other)), (7, 0));
    assert_eq!(host.legal(keep()).unwrap()["legal"], true);
    let next = host.answer(keep()).unwrap();
    closed(&settle(&mut host, next));
}

#[test]
fn the_requested_seat_starts() {
    for seat in [0, 1] {
        let mut request = duel([false, false]);
        request.first = Some(seat);
        let mut host = host();
        let mut now = host.create(request).unwrap();
        while now.view["turnInfo"]["activePlayerId"].is_null() {
            now = host.next().unwrap();
        }
        let first = format!("PLAYER_{}", seat + 1);
        assert_eq!(now.view["turnInfo"]["activePlayerId"], first);
    }
}

#[test]
fn an_announced_spell_can_be_taken_back() {
    let mut request = duel([true, false]);
    // Payment stays manual, so the announcement waits at its cost.
    request.preferences.auto_tap = false;
    let (mut host, mut now) = start(request);
    assert_eq!(host.cancel().unwrap_err(), "Nothing to cancel.");
    for _ in 0..400 {
        let count = |f: &Frame, pointer: &str| list(f.view.pointer(pointer).unwrap()).len();
        let answer = eager(&now.pending);
        let before = now;
        now = host.answer(answer.clone()).unwrap();
        if answer.get("initiateCast").is_some() {
            assert!(now.casting.is_some() && now.can_cancel);
            now = host.cancel().unwrap();
            assert!(now.casting.is_none());
            assert_eq!(now.pending["choiceType"], "PRIORITY_ACTION");
            assert_eq!(count(&now, "/zones/stack"), 0);
            for zone in ["/zones/hands/PLAYER_1", "/zones/battlefield"] {
                assert_eq!(count(&now, zone), count(&before, zone));
            }
            return;
        }
        now = settle(&mut host, now);
    }
    panic!("No spell could be cast.");
}

#[test]
fn a_conceding_player_ends_a_duel() {
    let (mut host, _) = start(duel([true, false]));
    let end = host.concede().unwrap();
    assert_eq!(end.mode, Mode::Over);
    assert_eq!(end.over["losers"], json!([1]));
    assert!(!host.replay().unwrap().is_empty());
    assert!(host.concede().is_err());
}

#[test]
fn a_shared_table_goes_on_after_one_player_concedes() {
    let pack = pack();
    let (mut host, _) = start(MatchRequest {
        format: "multiplayer".into(),
        seed: 1,
        decks: (0..3).map(|i| deck(&pack, i)).collect(),
        seats: [true, true, false].map(seat).to_vec(),
        ..duel([true, true])
    });
    let first = host.reveal().unwrap().chooser;
    let next = host.concede().unwrap();
    let next = settle(&mut host, next);
    assert_eq!(next.mode, Mode::Handoff);
    assert_ne!(next.chooser, first);
    let shown = host.reveal().unwrap();
    assert_eq!(shown.mode, Mode::Human);
    assert_eq!(open(&shown, shown.chooser.as_deref().unwrap()), 7);
}

#[test]
fn frames_for_the_next_person_carry_public_events_only() {
    let (mut host, mut now) = start(duel([true, true]));
    let mut covered = 0;
    for _ in 0..200 {
        let before = now.decisions;
        now = match now.mode {
            Mode::Auto => host.next(),
            Mode::Handoff => host.reveal(),
            Mode::Human => host.answer(simple(&now.pending)),
            Mode::Over => break,
        }
        .unwrap();
        // After a single decision the engine still knows what a spectator saw of it.
        if now.mode == Mode::Handoff && now.decisions == before + 1 {
            let seen = host
                .call("getDomainEvents", json!([host.session, "SPECTATOR"]))
                .unwrap();
            let seen: Vec<_> = list(&seen)
                .iter()
                .filter(|e| e["type"] != "RulesTraceEvent")
                .cloned()
                .collect();
            assert_eq!(now.events, seen);
            covered += now.events.len();
        }
    }
    assert!(covered > 0);
}

/// Every text in a value, names of members included.
fn texts<'a>(value: &'a Value, out: &mut BTreeSet<&'a str>) {
    match value {
        Value::String(s) => {
            out.insert(s);
        }
        Value::Array(items) => items.iter().for_each(|v| texts(v, out)),
        Value::Object(map) => map.iter().for_each(|(k, v)| {
            out.insert(k);
            texts(v, out);
        }),
        _ => {}
    }
}

/// Plays a match and compares each frame with what the engine alone knows. The secret part of
/// that is asked for here only: the host has no way to pass it on.
fn never_leaks(request: MatchRequest) {
    let decks = request.decks.clone();
    let mut host = host();
    let mut now = host.create(request).unwrap();
    // Definitions that were in the open at some time.
    let mut public = BTreeSet::new();
    let mut checked = 0;
    for _ in 0..180 {
        let secret = host
            .call("getOmniscientState", json!([host.session]))
            .unwrap();
        let viewer = now.view["viewerId"].as_str().map(String::from);
        let viewer = viewer.as_deref();
        let mut hidden = BTreeSet::new();
        for (zone, cards) in secret["zones"].as_object().unwrap() {
            if !matches!(zone.as_str(), "hands" | "libraries") {
                texts(cards, &mut hidden);
                public.extend(std::mem::take(&mut hidden).into_iter().map(String::from));
            }
        }
        for zone in ["hands", "libraries"] {
            for (owner, cards) in secret["zones"][zone].as_object().unwrap() {
                if zone == "hands" && viewer == Some(owner) {
                    continue;
                }
                for card in list(cards) {
                    hidden.extend(["objectId", "cardId"].map(|k| card[k].as_str().unwrap()));
                }
            }
        }
        for (i, deck) in decks.iter().enumerate() {
            if viewer != Some(&format!("PLAYER_{}", i + 1)) {
                hidden.extend(
                    list(&deck["main"])
                        .iter()
                        .filter_map(|e| e["cardDefId"].as_str()),
                );
            }
        }
        // What the viewer's own deck holds is no secret to them.
        if let Some(own) = viewer.and_then(|v| v.strip_prefix("PLAYER_")?.parse::<usize>().ok()) {
            let mut mine = BTreeSet::new();
            texts(&decks[own - 1], &mut mine);
            hidden.retain(|id| !mine.contains(id));
        }
        // The value that is turned into dictionaries, member for member.
        let mode = now.mode;
        let pending = now.pending.clone();
        let mut frame = now.into_value();
        // Cards that somebody searches are open to them alone, and only while they choose.
        if let Some(cards) = frame.as_object_mut().unwrap().remove("revealed") {
            assert_eq!(mode, Mode::Human);
            let asked: BTreeSet<_> = ["candidates", "cards"]
                .into_iter()
                .flat_map(|key| list(&pending["payload"][key]))
                .map(|id| format!("OBJ_{id}"))
                .collect();
            assert!(
                cards
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|id| asked.contains(id))
            );
        }
        let mut shown = BTreeSet::new();
        texts(&frame, &mut shown);
        let leaked: Vec<_> = shown
            .intersection(&hidden)
            .filter(|id| !public.contains(**id))
            .collect();
        assert!(leaked.is_empty(), "{leaked:?} in {frame}");
        assert_eq!(pending.is_null(), mode != Mode::Human);
        if mode == Mode::Human {
            assert_eq!(frame["chooser"].as_str(), viewer);
        }
        checked += 1;
        now = match mode {
            Mode::Auto => host.next(),
            Mode::Handoff => host.reveal(),
            Mode::Human => {
                let tried = host.answer(eager(&pending));
                tried.or_else(|_| host.answer(simple(&pending)))
            }
            Mode::Over => break,
        }
        .unwrap();
    }
    assert!(checked > 100);
}

#[test]
fn no_hidden_card_reaches_a_frame_of_a_duel() {
    never_leaks(duel([true, false]));
}

#[test]
fn no_hidden_card_reaches_a_frame_of_a_shared_table() {
    never_leaks(duel([true, true]));
}

#[test]
fn no_hidden_card_reaches_a_spectator() {
    never_leaks(duel([false, false]));
}

/// Turns an instant of the first deck into a synthetic one that looks for a creature.
fn teach_search(host: &mut MatchHost, hash: &str) -> Value {
    let effect = json!({
        "op": "SEARCH_LIBRARY", "player": { "ref": "CONTROLLER" }, "count": { "LITERAL": 1 },
        "toZone": "HAND", "selector": { "zones": ["LIBRARY"], "pred": "IS_CREATURE" },
    });
    let ability =
        json!({ "kind": "SPELL", "abilityId": "a0", "textSpan": [0, 0], "effect": [effect] });
    let id = host_card();
    let change = json!({
        "sourceId": id, "rulesTextHash": hash.repeat(64), "overrideSource": null, "tests": [],
        "change": { "ability": [{ "id": "a0" }, ability] },
    });
    host.call("registerCardOverrides", json!([[change]]))
        .unwrap()
}
/// The cheapest instant of the first deck.
fn host_card() -> String {
    let pack = pack();
    let entries = pack["decks"][0]["deck"]["main"].clone();
    list(&entries)
        .iter()
        .filter_map(|e| e["cardDefId"].as_str())
        .find(|id| pack["cards"][*id]["types"] == json!(["Instant"]))
        .unwrap()
        .to_owned()
}

/// Turns the cheapest instant of the first deck into a synthetic one with an {X} in its cost.
fn teach_x(host: &mut MatchHost) -> Value {
    let id = host_card();
    let mut card = host.call("getCardDefinition", json!([id])).unwrap();
    let cost = card["faces"][0]["manaCost"].as_str().unwrap();
    card["faces"][0]["manaCost"] = json!(format!("{{X}}{cost}"));
    card["faces"][0]["abilities"] = json!([{
        "kind": "SPELL", "abilityId": "a0", "textSpan": [0, 0],
        "targets": [{
            "slot": 0, "min": 1, "max": 1,
            "selector": { "zones": ["BATTLEFIELD"], "pred": "IS_CREATURE" },
        }],
        "effect": [{
            "op": "DEAL_DAMAGE", "source": { "ref": "SELF" }, "amount": "X",
            "recipients": { "ref": "TARGET", "slot": 0 },
        }],
    }]);
    card["cardDefId"] = json!("test.x");
    let card: CardDefinitionDSL = serde_json::from_value(card).unwrap();
    let card = card.seal().unwrap();
    host.call("registerCardDefinitions", json!([[card]]))
        .unwrap()
}

/// REQ-CAST-001, CR 107.3a: a computer player announces an X that kills its target and that its
/// lands can pay, and taps no more lands than that.
#[test]
fn computer_players_announce_a_useful_x() {
    let mut host = host();
    let report = teach_x(&mut host);
    assert!(list(&report["rejected"]).is_empty(), "{report}");
    let id = host_card();
    let tapped = |state: &Value| {
        list(&state["zones"]["battlefield"])
            .iter()
            .filter(|c| c["status"]["tapped"] == true)
            .count()
    };
    // One decision at a time.
    host.budget = Duration::ZERO;
    let mut casts = 0;
    for seed in 12..18 {
        let mut request = duel([false, false]);
        request.seed = seed;
        for entry in request.decks[0]["main"].as_array_mut().unwrap() {
            if entry["cardDefId"] == id.as_str() {
                entry["cardDefId"] = json!("test.x");
            }
        }
        let mut now = host.create(request).unwrap();
        let mut before = 0;
        let mut source = Value::Null;
        let mut total = None;
        while now.mode != Mode::Over && casts == 0 {
            let q = host.pending.clone();
            let state = host
                .call("getOmniscientState", json!([host.session]))
                .unwrap();
            let spell = list(&state["zones"]["stack"])
                .iter()
                .find(|c| c["cardDefId"] == "test.x");
            match q["choiceType"].as_str() {
                Some("CHOOSE_COSTS_AND_X") if q["payload"]["xRange"].is_array() => {
                    before = tapped(&state);
                    source = q["reason"]["source"].clone();
                }
                Some("PAY_MANA_AND_COSTS") if q["reason"]["source"] == source => {
                    let cost = crate::host::mana(q["payload"]["lockedTotal"].as_str().unwrap());
                    let cost = cost.unwrap();
                    let cost = cost.as_object().unwrap().values();
                    total = Some(cost.filter_map(Value::as_u64).sum::<u64>());
                }
                Some("PRIORITY_ACTION") => {
                    if let (Some(spell), Some(total)) = (spell, total.take()) {
                        let x = total - 1;
                        assert_eq!(tapped(&state) - before, usize::try_from(total).unwrap());
                        let target = &spell["announcement"]["targets"][0]["target"]["id"];
                        let hit = list(&state["zones"]["battlefield"])
                            .iter()
                            .find(|c| c["objectId"] == *target)
                            .unwrap_or_else(|| panic!("{}", spell["announcement"]));
                        let face = &hit["evaluatedCharacteristics"];
                        assert!(face["toughness"].as_u64().unwrap() <= x, "X is {x}: {face}");
                        casts += 1;
                    }
                }
                _ => {}
            }
            now = host.next().unwrap();
        }
        if casts > 0 {
            return;
        }
    }
    panic!("No spell with an X was cast.");
}

/// REQ-CORE-004: a search shows its candidates to the person who searches, and nothing else.
#[test]
fn a_search_shows_real_cards_to_the_searcher_alone() {
    let mut host = host();
    let report = teach_search(&mut host, "0");
    assert_eq!(list(&report["accepted"]).len(), 1, "{report}");
    // A short match may end before the card is drawn; the next seed deals other cards.
    let mut seeds = 11..41;
    let mut deal = |host: &mut MatchHost| {
        let seed = seeds.next().expect("no match had a search");
        host.create(MatchRequest {
            seed,
            ..duel([true, false])
        })
        .unwrap()
    };
    let mut now = deal(&mut host);
    for _ in 0..4000 {
        now = settle(&mut host, now);
        if now.mode == Mode::Over {
            now = deal(&mut host);
            continue;
        }
        assert_eq!(now.mode, Mode::Human);
        let q = now.pending.clone();
        if q["choiceType"] == "SELECT_OBJECTS_FROM_ZONE" && !now.revealed.is_empty() {
            let secret = host
                .call("getOmniscientState", json!([host.session]))
                .unwrap();
            let library = list(&secret["zones"]["libraries"]["PLAYER_1"]);
            let asked: BTreeSet<_> = list(&q["payload"]["candidates"])
                .iter()
                .map(|n| format!("OBJ_{n}"))
                .collect();
            assert_eq!(now.revealed.len(), asked.len());
            for (id, card) in &now.revealed {
                assert!(asked.contains(id) && card["cardDefId"].is_string());
                assert!(library.contains(card), "{card}");
            }
            assert!(now.into_value()["revealed"].is_object());
            // The next frame has moved on.
            let next = host.answer(simple(&q)).unwrap();
            assert!(next.into_value().get("revealed").is_none());
            return;
        }
        assert!(now.revealed.is_empty());
        let tried = host.answer(eager(&q));
        now = tried.or_else(|_| host.answer(simple(&q))).unwrap();
    }
    panic!("Nobody searched.");
}

/// REQ-CORE-004: computer players search too, and no frame says what they saw.
#[test]
fn spectators_see_nothing_of_a_search() {
    let mut host = host();
    teach_search(&mut host, "0");
    let mut now = host.create(duel([false, false])).unwrap();
    for _ in 0..120 {
        if now.mode == Mode::Over {
            break;
        }
        assert!(now.into_value().get("revealed").is_none());
        now = host.next().unwrap();
    }
}

fn object_number(card: &Value) -> Value {
    let id = card["objectId"].as_str().unwrap();
    json!(id.trim_start_matches("OBJ_").parse::<u64>().unwrap())
}

/// REQ-CAST-001: a payment happens by itself only from abilities that cost the tap and just make mana.
#[test]
fn only_plain_mana_abilities_tap_by_themselves() {
    let add = json!([{ "op": "NATIVE_EFFECT", "id": "native.mana.add", "params": {} }]);
    let hurts = json!([add[0], { "op": "DEAL_DAMAGE" }]);
    let gift = json!([{ "op": "NATIVE_EFFECT", "id": "native.mana.add", "params": { "spellBenefit": {} } }]);
    let either = json!([{ "op": "CHOOSE_MODE", "modes": [{ "effect": add }, { "effect": add }] }]);
    let tap = json!([{ "cost": "TAP_SOURCE" }]);
    let card = json!({ "abilities": [
        { "abilityId": "plain", "cost": tap, "effect": add },
        { "abilityId": "either", "cost": tap, "effect": either },
        { "abilityId": "hurts", "cost": tap, "effect": hurts },
        { "abilityId": "gift", "cost": tap, "effect": gift },
        { "abilityId": "life", "cost": [tap[0], { "cost": "PAY_LIFE" }], "effect": add },
    ] });
    for (id, free) in [
        ("plain", true),
        ("either.mana.r", true),
        ("intrinsic:Forest", true),
        ("hurts", false),
        ("gift", false),
        ("life", false),
        ("unknown", false),
    ] {
        assert_eq!(free_tap(&card, id), free, "{id}");
    }
}

/// REQ-EVENT-002: only triggers without any difference are put in order by themselves.
#[test]
fn equal_triggers_need_no_order() {
    let card = |id: &str, name: &str| json!({ "objectId": id, "cardDefId": name });
    let table = [
        card("OBJ_1", "a"),
        card("OBJ_2", "a"),
        card("OBJ_3", "b"),
        json!({ "objectId": "OBJ_4", "cardDefId": "a", "status": { "faceDown": true } }),
    ];
    let same = |labels: &[&str]| {
        let labels: Vec<Value> = labels.iter().map(|l| json!(l)).collect();
        same_triggers(&labels, &table)
    };
    assert!(same(&["object 1 ability x", "object 2 ability x"]));
    assert!(!same(&["object 1 ability x", "object 2 ability y"]));
    assert!(!same(&["object 1 ability x", "object 3 ability x"]));
    assert!(!same(&["object 1 ability x", "object 4 ability x"]));
    assert!(!same(&[
        "object 1 ability x with who=player 1",
        "object 2 ability x with who=player 2"
    ]));
    assert!(!same(&[]));
}

/// REQ-CORE-004: the rest of a looked-at pile is shown beside the candidates, and no other pile.
#[test]
fn seen_cards_lie_beside_the_candidates() {
    let seen = |zone: &str, owner: &str, id: &str| json!({ "zone": zone, "card": { "objectId": id, "ownerId": owner } });
    let shown = json!([
        seen("HAND", "PLAYER_2", "OBJ_1"),
        seen("HAND", "PLAYER_2", "OBJ_2"),
        seen("HAND", "PLAYER_3", "OBJ_3"),
        seen("EXILE", "PLAYER_2", "OBJ_4"),
    ]);
    let mut q =
        json!({ "choiceType": "SELECT_OBJECTS_FROM_ZONE", "payload": { "candidates": [1] } });
    assert_eq!(beside(&q, &shown), [json!("OBJ_2")]);
    q["choiceType"] = json!("CHOOSE_TARGETS");
    assert!(beside(&q, &shown).is_empty());
}

/// REQ-CORE-004: whatever a request names, only unseen library cards are filled in.
#[test]
fn only_asked_library_cards_are_revealed() {
    let (mut host, now) = start(duel([true, false]));
    let secret = host
        .call("getOmniscientState", json!([host.session]))
        .unwrap();
    let zone = |zone: &str, seat: &str| list(&secret["zones"][zone][seat]).to_vec();
    let library = zone("libraries", "PLAYER_1");
    let numbers: Vec<_> = [
        &library[0],
        &library[1],
        &zone("hands", "PLAYER_1")[0],
        &zone("hands", "PLAYER_2")[0],
    ]
    .map(object_number)
    .to_vec();
    let q = |kind: &str, key: &str, ids: &[Value]| json!({ "choiceType": kind, "payload": { key: ids } });
    let search = q("SELECT_OBJECTS_FROM_ZONE", "candidates", &numbers);
    let shown = host.revealed(&search, &now.view, &json!([])).unwrap();
    let ids: BTreeSet<_> = shown.keys().map(String::as_str).collect();
    let first = library[0]["objectId"].as_str().unwrap();
    let second = library[1]["objectId"].as_str().unwrap();
    assert_eq!(ids, BTreeSet::from([first, second]));
    assert_eq!(shown[first], library[0]);
    // Other requests and odd shapes reveal nothing.
    for odd in [
        q("CHOOSE_TARGETS", "candidates", &numbers),
        q("SELECT_OBJECTS_FROM_ZONE", "cards", &numbers),
        q(
            "SELECT_OBJECTS_FROM_ZONE",
            "candidates",
            &[json!("x"), json!({}), json!(-1)],
        ),
        json!({ "choiceType": "ORDER_CARDS" }),
        Value::Null,
    ] {
        assert!(
            host.revealed(&odd, &now.view, &json!([]))
                .unwrap()
                .is_empty()
        );
    }
    // An order needs cards that the viewer knows, and one known copy covers one card.
    let twice = |card: &Value| -> Vec<Value> {
        let same = library
            .iter()
            .filter(|c| c["cardDefId"] == card["cardDefId"]);
        same.take(2).map(object_number).collect()
    };
    let (card, same) = library
        .iter()
        .map(|c| (c, twice(c)))
        .find(|(_, same)| same.len() == 2)
        .unwrap();
    let order = q("ORDER_CARDS", "cards", &same);
    let mut known = now.view.clone();
    known["zones"]["libraries"]["PLAYER_1"]["knownContents"] = json!([]);
    assert!(
        host.revealed(&order, &known, &json!([]))
            .unwrap()
            .is_empty()
    );
    known["zones"]["libraries"]["PLAYER_1"]["knownContents"] = json!([card["cardDefId"]]);
    let shown = host.revealed(&order, &known, &json!([])).unwrap();
    assert_eq!(
        shown.keys().collect::<Vec<_>>(),
        [&format!("OBJ_{}", same[0])]
    );
}

/// REQ-CORE-004: a shared screen between two people shows nothing of a search.
#[test]
fn a_handoff_reveals_no_cards() {
    let (mut host, now) = start(duel([true, true]));
    assert_eq!(now.mode, Mode::Handoff);
    let secret = host
        .call("getOmniscientState", json!([host.session]))
        .unwrap();
    let ids: Vec<_> = list(&secret["zones"]["libraries"]["PLAYER_1"])
        .iter()
        .map(object_number)
        .collect();
    host.pending = json!({
        "chooser": 1, "requestId": 1, "choiceType": "SELECT_OBJECTS_FROM_ZONE",
        "payload": { "candidates": ids },
    });
    let frame = host.frame().unwrap();
    assert_eq!(frame.mode, Mode::Handoff);
    let frame = frame.into_value();
    assert!(frame.get("revealed").is_none() && frame.get("paymentPreview").is_none());
}

/// REQ-CAST-001: optional members are absent, never null.
#[test]
fn ordinary_frames_have_no_optional_members() {
    let (_, now) = start(duel([true, false]));
    let frame = now.into_value();
    for key in ["revealed", "paymentPreview", "notCancelled"] {
        assert!(frame.get(key).is_none(), "{key}");
    }
}

#[test]
fn cards_for_a_graveyard_are_ordered_by_themselves_unless_asked_for() {
    let mut host = host();
    let order = |to: &[&str]| {
        json!({
            "choiceType": "ORDER_CARDS", "chooser": 1,
            "payload": { "cards": [4, 5], "destinations": to },
            "defaultOnTimeout": { "submitOrdering": { "top": [], "bottom": [], "graveyard": [4, 5] } },
        })
    };
    let yard = order(&["Graveyard"]);
    let mut prefs = Preferences {
        auto_pass: false,
        ..Preferences::default()
    };
    host.run(Request::Preferences(prefs)).unwrap();
    assert_eq!(
        host.obvious(&yard).unwrap(),
        Some(yard["defaultOnTimeout"].clone())
    );
    // A choice between places is a real one.
    assert_eq!(host.obvious(&order(&["Top", "Graveyard"])).unwrap(), None);
    prefs.order_graveyard = true;
    host.run(Request::Preferences(prefs)).unwrap();
    assert_eq!(host.obvious(&yard).unwrap(), None);
}

#[test]
fn questions_with_a_single_answer_answer_themselves() {
    let mut host = host();
    let ask = |kind: &str, max: u64, payload: Value, own: Value| json!({ "choiceType": kind, "chooser": 1, "min": 1, "max": max, "payload": payload, "defaultOnTimeout": own });
    let modes = |labels: &[&str], costs: &[&str]| {
        let payload = json!({ "labels": labels, "modeCosts": costs, "repeatsAllowed": false });
        ask("CHOOSE_MODES", 1, payload, Value::Null)
    };
    let enters = |effects: &[&str], event: &str| {
        let payload = json!({ "event": event, "effects": effects });
        ask("CHOOSE_REPLACEMENT_EFFECT", 1, payload, Value::Null)
    };
    let cost = |alternatives: &[&str], x: Value, chosen: Value| {
        let payload = json!({ "alternativeCosts": alternatives, "additionalCosts": [], "xRange": x, "symbolSlots": [], "harmonizeCandidates": [] });
        let own = json!({ "configureCosts": { "alternative": chosen, "additional": [], "x": null, "symbol_options": [], "harmonize": null } });
        ask("CHOOSE_COSTS_AND_X", 1, payload, own)
    };
    let may = |max| {
        let payload = json!({ "description": "Swap it" });
        ask("CHOOSE_OPTIONAL_TRIGGER", max, payload, Value::Null)
    };
    let targets = |ids: &[u64], count: u64| {
        let legal: Vec<Value> = ids.iter().map(|id| json!({ "player": id })).collect();
        let slot = json!({ "min": count, "max": count, "legal": legal, "current": [] });
        let payload = json!({ "slots": [slot], "mayKeepIllegal": false });
        ask("CHOOSE_TARGETS", 1, payload, Value::Null)
    };
    let players = |ids: &[u64]| ask("CHOOSE_PLAYER", 1, json!({ "players": ids }), Value::Null);
    let first = json!({ "selectReplacement": { "index": 0 } });
    let only = cost(&["Free"], Value::Null, json!(0));
    for (question, answer) in [
        (
            targets(&[2], 1),
            json!({ "selectTargets": { "targets": [[{ "player": 2 }]] } }),
        ),
        (may(0), json!("no")),
        (
            modes(&["One"], &[""]),
            json!({ "selectModes": { "modes": [0] } }),
        ),
        (players(&[2]), json!({ "submitPlayer": { "player": 2 } })),
        (
            enters(&["7:f0a0.entry.0", "7:f0a0.entry.1"], "ZONE_CHANGE"),
            first.clone(),
        ),
        (enters(&["7:f0a0", "7:f0a0.t"], "ZONE_CHANGE"), first),
        (only.clone(), only["defaultOnTimeout"].clone()),
    ] {
        assert_eq!(host.obvious(&question).unwrap(), Some(answer), "{question}");
    }
    for question in [
        may(1),
        modes(&["One", "Two"], &["", ""]),
        modes(&["One"], &["{2}"]),
        players(&[1, 2]),
        targets(&[1, 2], 1),
        enters(&["7:f0a0", "7:f0a1"], "ZONE_CHANGE"),
        enters(&["7:f0a0", "8:f0a0"], "ZONE_CHANGE"),
        enters(&["7:f0a0.entry.0", "7:f0a0.entry.1"], "DAMAGE"),
        cost(&["Free", "Trade"], Value::Null, json!(0)),
        cost(&["Free"], json!([0, 4]), json!(0)),
        cost(&["Free"], Value::Null, Value::Null),
    ] {
        assert_eq!(host.obvious(&question).unwrap(), None, "{question}");
    }
}

#[test]
fn printed_kinds_are_learned_from_the_cards() {
    let mut host = host();
    let mut card = host
        .call("getCardDefinition", json!([host_card()]))
        .unwrap();
    let mut add = |id: &str, kinds: &[&str]| {
        card["cardDefId"] = json!(id);
        card["faces"][0]["cardTypes"] = json!(["Creature"]);
        card["faces"][0]["subtypes"] = json!(kinds);
        let own: CardDefinitionDSL = serde_json::from_value(card.clone()).unwrap();
        let own = own.seal().unwrap();
        let report = host
            .call("registerCardDefinitions", json!([[own]]))
            .unwrap();
        assert_eq!(report["accepted"], json!([id]), "{report}");
    };
    add("test.one", &["Kin001", "Scout"]);
    add("test.two", &["Kin002", "Kin003"]);
    let words = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
    let printed = BTreeMap::from([
        ("test.one".to_owned(), words(&["Glimmerling", "Scout"])),
        ("test.two".to_owned(), words(&["Duskling", "Dawnling"])),
        ("test.nobody".to_owned(), words(&["Ghostling"])),
    ]);
    let Reply::Data(kinds) = host.run(Request::Kinds(printed)).unwrap() else {
        panic!("no answer");
    };
    // Two unknown words could be meant either way.
    assert_eq!(kinds, json!({ "Kin001": "Glimmerling" }));
}

/// Passing with mana in the pool would lose it.
#[test]
fn nothing_passes_while_there_is_own_mana() {
    let (mut host, mut now) = start(duel([true, false]));
    for _ in 0..200 {
        let actions = list(&now.pending["payload"]["actions"]);
        let find = |key: &str| actions.iter().find(|a| a.get(key).is_some()).cloned();
        if let (None, Some(tap)) = (find("playLand"), find("activate")) {
            now = host.answer(tap).unwrap();
            let mana = &now.view["players"][0]["manaPool"];
            assert!(!list(mana).is_empty(), "{mana}");
            assert_eq!(now.mode, Mode::Human);
            assert_eq!(now.pending["choiceType"], "PRIORITY_ACTION");
            return;
        }
        let answer = find("playLand").unwrap_or_else(|| simple(&now.pending));
        now = host.answer(answer).unwrap();
        now = settle(&mut host, now);
    }
    panic!("No land could be tapped.");
}

#[test]
fn stops_are_only_made_when_wanted() {
    // Does a match ever wait for the player on their own spell, and in their own end step?
    let stops = |preferences: Preferences| {
        let mut request = duel([true, false]);
        request.preferences = preferences;
        let (mut host, mut now) = start(request);
        let mut found = (false, false);
        for _ in 0..60 {
            if now.mode != Mode::Human {
                break;
            }
            if now.pending["choiceType"] == "PRIORITY_ACTION" {
                let top = &now.view["zones"]["stack"][0];
                let turn = &now.view["turnInfo"];
                found.0 |= top["controllerId"] == "PLAYER_1";
                found.1 |= turn["step"] == "END" && turn["activePlayerId"] == "PLAYER_1";
            }
            let tried = host.answer(eager(&now.pending));
            now = tried
                .or_else(|_| host.answer(simple(&now.pending)))
                .unwrap();
            now = settle(&mut host, now);
        }
        found
    };
    assert_eq!(stops(Preferences::default()), (false, false));
    let both = Preferences {
        stop_own_spell: true,
        stop_end_step: true,
        ..Preferences::default()
    };
    assert_eq!(stops(both), (true, true));
}

/// Plays until a spell waits at its cost, with payment by hand.
fn at_a_payment() -> (MatchHost, Frame) {
    let mut request = duel([true, false]);
    request.preferences.auto_tap = false;
    let (mut host, mut now) = start(request);
    for _ in 0..400 {
        if now.pending["choiceType"] == "PAY_MANA_AND_COSTS" {
            return (host, now);
        }
        now = host.answer(eager(&now.pending)).unwrap();
        now = settle(&mut host, now);
    }
    panic!("No spell could be cast.");
}

/// REQ-CAST-001: a take-back that did not work says so and keeps what happened.
#[test]
fn a_failed_take_back_is_admitted() {
    let (mut host, now) = at_a_payment();
    assert!(now.can_cancel);
    // As if a card had left the hand on the way.
    host.casting.as_mut().unwrap().before.hand += 1;
    let after = host.cancel().unwrap();
    assert!(after.not_cancelled);
    assert_eq!(after.into_value()["notCancelled"], true);
    // The next frame is an ordinary one.
    assert!(
        host.frame()
            .unwrap()
            .into_value()
            .get("notCancelled")
            .is_none()
    );

    let (mut host, _) = at_a_payment();
    let after = host.cancel().unwrap();
    assert!(!after.not_cancelled && after.casting.is_none());
}

/// REQ-CAST-001: the engine accepts what a preview offers.
#[test]
fn a_payment_preview_is_legal() {
    let (mut host, now) = at_a_payment();
    // The engine has a suggestion here, so the frame needs no preview.
    assert!(!now.advice["payment"].is_null() && now.payment_preview.is_none());
    assert_eq!(host.payment_preview(&now.pending, &now.advice), None);
    let none = json!({ "payment": null });
    let preview = host.payment_preview(&now.pending, &none).unwrap();
    let paid = &preview["answer"]["payCosts"];
    assert_eq!(paid["auto_pay"], now.pending["payload"]["autoPay"]);
    assert_eq!(paid["methods"], json!([]));
    let taps = list(&paid["mana_abilities"]);
    let sources = list(&preview["sources"]);
    assert!(!taps.is_empty() && !sources.is_empty() && sources.len() <= taps.len());
    assert_eq!(sources[0], format!("OBJ_{}", taps[0][0]));
    assert_eq!(
        host.legal(preview["answer"].clone()).unwrap()["legal"],
        true
    );
    // Without mana in the cost there is nothing to tap.
    let mut free = now.pending.clone();
    free["payload"]["lockedTotal"] = json!("TAP_SOURCE");
    assert_eq!(host.payment_preview(&free, &none), None);
}

#[test]
fn costs_are_read_strictly() {
    assert_eq!(
        mana("{2}{W}{W}{C}{S}, TAP_SOURCE"),
        Some(json!({ "generic": 2, "white": 2, "colorless": 1, "snow": 1 }))
    );
    assert_eq!(
        mana("{U}{B}{R}{G}"),
        Some(json!({ "blue": 1, "black": 1, "red": 1, "green": 1 }))
    );
    for none in [
        "",
        "TAP_SOURCE",
        "{0}",
        "{X}{R}",
        "{W/U}",
        "{}",
        "{-1}",
        "{1",
        "{99999999999999999999}",
    ] {
        assert_eq!(mana(none), None, "{none}");
    }
}

#[test]
fn legality_reports_have_one_shape() {
    let (mut host, _) = start(duel([true, false]));
    let keys = ["failures", "invalidChoice", "legal", "redacted"];
    for answer in [keep(), json!("passPriority"), json!("nonsense")] {
        let Ok(report) = host.legal(answer) else {
            continue;
        };
        let report = report.as_object().unwrap();
        let mut names: Vec<_> = report.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, keys);
        assert!(report["failures"].is_array() && report["legal"].is_boolean());
    }
}

/// REQ-FMT-001: a deck check names what is missing from a card.
#[test]
fn deck_checks_tell_every_issue_and_gap() {
    let mut host = host();
    let deck = duel([true, false]).decks[0].clone();
    let good = host.inspect_deck("core-duel", &deck).unwrap();
    assert_eq!(
        good,
        json!({ "valid": true, "errors": [], "warnings": good["warnings"], "gaps": {} })
    );
    let mut bad = deck.clone();
    bad["sideboard"] = json!([{ "cardDefId": "test.nobody", "count": 1 }]);
    let bad = host.inspect_deck("core-duel", &bad).unwrap();
    assert_eq!(bad["valid"], false);
    let issue = list(&bad["errors"])
        .iter()
        .find(|e| e["cardDefId"] == "test.nobody")
        .unwrap();
    assert!(issue["code"].is_string() && issue["message"].is_string());
    // Written for another text, so the engine only knows it in part.
    let mut host = self::host();
    let report = teach_search(&mut host, "1");
    assert_eq!(list(&report["accepted"]).len(), 1, "{report}");
    let partial = host.inspect_deck("core-duel", &deck).unwrap();
    let gap = &partial["gaps"][host_card()];
    assert_eq!(gap["status"], "PARTIAL");
    for key in ["knownGaps", "residue", "faults"] {
        assert!(gap[key].is_array(), "{key}");
    }
}

/// An import in the smallest pieces: every answer, the first and the last included.
fn in_pieces(host: &mut MatchHost, receipt: &str) -> Vec<Value> {
    let mut told = vec![host.begin(&read("fpdb"), receipt).unwrap()];
    while told.last().unwrap()["step"] != "DONE" {
        told.push(host.work(Duration::ZERO).unwrap());
    }
    told
}
/// The steps in the order in which they came up.
fn came_up(told: &[Value]) -> Vec<&Value> {
    let mut steps: Vec<_> = told.iter().map(|now| &now["step"]).collect();
    steps.dedup();
    steps
}

/// REQ-API-002: an import tells its steps in order, and never goes back.
#[test]
fn an_import_goes_through_its_steps_in_pieces() {
    let mut host = MatchHost::new(Arc::default());
    let told = in_pieces(&mut host, "");
    let (last, before) = told.split_last().unwrap();
    assert_eq!(json!(came_up(&told)), last["steps"]);
    assert_eq!(
        last["steps"],
        json!(["VERIFY", "READ", "CHECK", "TRY", "FINISH", "DONE"])
    );
    assert!(told.len() > 7, "{} pieces", told.len());
    for now in before {
        assert_eq!(now.as_object().unwrap().len(), 4, "{now}");
    }
    for pair in told.windows(2) {
        assert!(
            pair[0]["step"] != pair[1]["step"]
                || pair[0]["done"].as_u64() < pair[1]["done"].as_u64(),
            "{pair:?}"
        );
    }
    assert!(!list(&last["formats"]).is_empty() && last["receipt"].is_string());
    assert!(host.work(Duration::ZERO).is_err());
    assert!(host.create(duel([true, false])).is_ok());
}

/// REQ-API-002: with its receipt a database isn't checked and tried again.
#[test]
fn a_receipt_skips_the_checks() {
    let mut host = MatchHost::new(Arc::default());
    let first = in_pieces(&mut host, "").pop().unwrap();
    let again = in_pieces(&mut host, first["receipt"].as_str().unwrap());
    assert_eq!(
        json!(came_up(&again)),
        json!(["VERIFY", "READ", "FINISH", "DONE"])
    );
    let last = again.last().unwrap();
    assert_eq!(last["receipt"], first["receipt"]);
    assert_eq!(last["formats"], first["formats"]);
    assert!(host.create(duel([true, false])).is_ok());
}

/// REQ-API-002: an unusable receipt is no error, only slower.
#[test]
fn a_bad_receipt_is_ignored() {
    for receipt in ["nonsense", "{}", r#"{"engine":"","file":"","faults":{}}"#] {
        let mut host = MatchHost::new(Arc::default());
        let told = in_pieces(&mut host, receipt);
        assert_eq!(told.last().unwrap()["steps"][2], "CHECK", "{receipt}");
    }
}

/// REQ-API-002: the cards before stay in use until the new ones are complete.
#[test]
fn an_unfinished_or_failed_import_keeps_the_cards() {
    let (mut host, _) = start(duel([true, false]));
    host.begin(&read("fpdb"), "").unwrap();
    host.work(Duration::ZERO).unwrap();
    assert_eq!(host.legal(keep()).unwrap()["legal"], true);
    let mut damaged = read("fpdb");
    *damaged.last_mut().unwrap() ^= 1;
    assert!(host.load(&damaged).is_err());
    assert!(host.work(Duration::ZERO).is_err());
    assert!(host.begin(b"no database", "").is_err());
    assert_eq!(host.legal(keep()).unwrap()["legal"], true);
}

/// REQ-API-002: after a crash the finished database is there again, not one that was being read.
#[test]
fn a_crash_during_an_import_keeps_the_cards_before() {
    let mut host = Durable::new(Arc::default());
    let begin = |database, receipt: &str| Request::Begin {
        database,
        receipt: receipt.into(),
    };
    host.run(begin(read("fpdb"), "")).unwrap();
    // Nothing is complete yet.
    host.recover();
    assert!(host.run(Request::Create(duel([true, false]))).is_err());
    host.run(begin(read("fpdb"), "")).unwrap();
    let Reply::Data(done) = host.run(Request::Work(Duration::MAX)).unwrap() else {
        panic!("no answer");
    };
    assert_eq!(done["step"], "DONE");
    let mut damaged = read("fpdb");
    *damaged.last_mut().unwrap() ^= 1;
    host.run(begin(damaged, "")).unwrap();
    host.recover();
    assert!(host.run(Request::Create(duel([true, false]))).is_ok());
}

/// REQ-ING-017: a card update changes an older database once. A crash later doesn't bring it back.
#[test]
fn a_card_update_changes_an_older_database() {
    let mut host = Durable::new(Arc::default());
    let data = |reply| match reply {
        Reply::Data(now) => now,
        other => panic!("{other:?}"),
    };
    let begin = |database| Request::Begin {
        database,
        receipt: String::new(),
    };
    assert!(host.run(Request::Update(test_file("lumen.fpup"))).is_err());
    assert!(host.run(Request::Pending).is_err());
    let changes = |replaced, current| json!({ "replaced": replaced, "added": 0, "current": current, "kept": 0 });
    host.run(begin(test_file("earlier.fpdb"))).unwrap();
    assert!(host.run(Request::Update(read("fpdb"))).is_err());
    let now = data(host.run(Request::Update(test_file("lumen.fpup"))).unwrap());
    assert_eq!(now["update"], changes(1, 0));
    let Reply::Bytes(renewed) = host.run(Request::Pending).unwrap() else {
        panic!("no database");
    };
    assert!(renewed != test_file("earlier.fpdb"));
    let done = data(host.run(Request::Work(Duration::MAX)).unwrap());
    assert_eq!(done["aside"], 0);
    assert!(host.run(Request::Pending).is_err());
    host.recover();
    assert!(host.run(Request::Create(duel([true, false]))).is_ok());
    assert!(host.database == renewed);
    host.run(begin(renewed)).unwrap();
    let now = data(host.run(Request::Update(test_file("lumen.fpup"))).unwrap());
    assert_eq!(now["update"], changes(0, 1));
}

/// REQ-API-002: the thread stops between two pieces when nobody waits any more.
#[test]
fn an_import_stops_when_told() {
    let stop = Arc::new(AtomicBool::new(true));
    let mut host = MatchHost::new(stop);
    host.begin(&read("fpdb"), "").unwrap();
    let now = host.work(Duration::MAX).unwrap();
    assert_ne!(now["step"], "DONE");
    assert!(now.get("formats").is_none());
}

/// REQ-API-002: the pieces of an import grow and shrink with the time that they take.
#[test]
fn pieces_aim_at_the_same_time() {
    let ms = Duration::from_millis;
    assert_eq!(pace(100, ms(50)), 100);
    assert_eq!(pace(100, ms(100)), 50);
    assert_eq!(pace(100, ms(1)), 400);
    assert_eq!(pace(100, Duration::ZERO), 400);
    assert_eq!(pace(1, ms(5000)), 1);
    assert_eq!(pace(u64::MAX, Duration::ZERO), u64::MAX);
}

/// REQ-ING-008: a card that isn't fully read tells the lines that do nothing.
#[test]
fn gaps_name_the_unread_lines() {
    let mut host = host();
    let mut card = host
        .call("getCardDefinition", json!([host_card()]))
        .unwrap();
    card["cardDefId"] = json!("test.unread");
    card["supportStatus"] = json!("PARTIAL");
    card["faces"][0]["abilities"] = json!([]);
    card["faces"][0]["text"][0]["text"] = json!("Unread test words");
    let card: CardDefinitionDSL = serde_json::from_value(card).unwrap();
    let card = card.seal().unwrap();
    let report = host
        .call("registerCardDefinitions", json!([[card]]))
        .unwrap();
    assert_eq!(report["accepted"], json!(["test.unread"]), "{report}");
    let ids = ["test.unread", "test.nobody", &host_card()].map(String::from);
    let Reply::Data(gaps) = host.run(Request::Gaps(ids.to_vec())).unwrap() else {
        panic!("no answer");
    };
    assert_eq!(gaps.as_object().unwrap().len(), 1, "{gaps}");
    let gap = &gaps["test.unread"];
    assert_eq!(gap["status"], "PARTIAL");
    assert_eq!(gap["residue"][0]["text"], "Unread test words");
    assert_eq!(gap["residue"][0]["line"], 0);
    assert!(gap["knownGaps"].is_array() && gap["faults"].is_array());
}

/// REQ-ING-008, REQ-API-002: neither a look at the gaps nor an unfinished import loses a moment.
#[test]
fn gaps_and_imports_keep_the_planned_moment() {
    let mut ahead = Ahead::new(Durable::new(Arc::default()));
    ahead.handle(Request::Load(read("fpdb"))).unwrap();
    ahead.handle(Request::Create(duel([false, false]))).unwrap();
    ahead.handle(Request::Gaps(vec![host_card()])).unwrap();
    assert!(ahead.planned());
    ahead.play();
    ahead.handle(Request::Gaps(vec![host_card()])).unwrap();
    ahead
        .handle(Request::Begin {
            database: read("fpdb"),
            receipt: String::new(),
        })
        .unwrap();
    ahead.handle(Request::Work(Duration::ZERO)).unwrap();
    let Reply::Frame(next) = ahead.handle(Request::Next).unwrap() else {
        panic!("no frame");
    };
    assert_eq!(next.seq, 2);
    // The match ends with its cards.
    ahead.handle(Request::Work(Duration::MAX)).unwrap();
    assert!(!ahead.planned());
    assert!(ahead.handle(Request::Next).is_err());
}

/// Saving a replay changes nothing in the match.
#[test]
fn a_replay_keeps_the_planned_moment() {
    let mut ahead = Ahead::new(Durable::new(Arc::default()));
    ahead.handle(Request::Load(read("fpdb"))).unwrap();
    ahead.handle(Request::Create(duel([false, false]))).unwrap();
    ahead.play();
    let Reply::Bytes(log) = ahead.handle(Request::Replay).unwrap() else {
        panic!("no log");
    };
    assert!(!log.is_empty());
    let Reply::Frame(next) = ahead.handle(Request::Next).unwrap() else {
        panic!("no frame");
    };
    assert_eq!(next.seq, 2);
}

#[test]
fn every_moment_arrives_once_and_in_order() {
    let play = |early: bool| {
        let mut ahead = Ahead::new(Durable::new(Arc::default()));
        ahead.handle(Request::Load(read("fpdb"))).unwrap();
        let mut request = duel([true, false]);
        request.seed = 5;
        let mut call = |request| {
            let reply = ahead.handle(request).unwrap();
            if early && ahead.planned() {
                ahead.play();
                // Changes nothing in the match, so the planned moment stays.
                ahead.handle(Request::Legal(json!("passPriority"))).unwrap();
            }
            match reply {
                Reply::Frame(frame) => *frame,
                other => panic!("{other:?}"),
            }
        };
        let mut now = call(Request::Create(request));
        let mut story = Vec::new();
        for asked in 0..12 {
            while now.mode == Mode::Auto {
                now = call(Request::Next);
                assert_eq!(now.seq, story.len() as u64 + asked + 2);
                story.push(now.view["stateHash"].clone());
            }
            now = call(Request::Answer(simple(&now.pending)));
        }
        now.view["stateHash"].clone()
    };
    assert_eq!(play(true), play(false));
}

#[test]
fn checking_a_draft_preserves_the_held_moment() {
    let mut ahead = Ahead::new(Durable::new(Arc::default()));
    ahead.handle(Request::Load(read("fpdb"))).unwrap();
    ahead.handle(Request::Create(duel([false, false]))).unwrap();
    let check = || Request::InspectDeck {
        format: "core-duel".into(),
        deck: json!({"main": [], "sideboard": []}),
    };
    ahead.handle(check()).unwrap();
    assert!(ahead.planned());
    ahead.play();
    ahead.handle(check()).unwrap();
    let Reply::Frame(next) = ahead.handle(Request::Next).unwrap() else {
        panic!("no frame");
    };
    assert_eq!(next.seq, 2);
}

#[test]
fn a_request_overtakes_the_planned_moment() {
    let mut ahead = Ahead::new(Durable::new(Arc::default()));
    ahead.handle(Request::Load(read("fpdb"))).unwrap();
    ahead.handle(Request::Create(duel([false, false]))).unwrap();
    assert!(ahead.planned());
    ahead.play();
    assert!(!ahead.planned());
    let Ok(Reply::Frame(first)) = ahead.handle(Request::Create(duel([true, true]))) else {
        panic!("no frame");
    };
    let Ok(Reply::Frame(next)) = ahead.handle(Request::Next) else {
        panic!("no frame");
    };
    assert_eq!((first.seq, next.seq), (1, 2));
}

#[test]
fn a_panic_becomes_an_error() {
    struct Fragile(u32);
    impl Host for Fragile {
        fn run(&mut self, _: Request) -> Result<Reply, String> {
            assert!(self.0 > 0, "nothing left");
            Ok(Reply::Nothing)
        }
        fn recover(&mut self) {
            self.0 = 1;
        }
    }
    let mut ahead = Ahead::new(Fragile(0));
    let error = ahead.handle(Request::Next).unwrap_err();
    assert_eq!(error, "The rules engine stopped: nothing left");
    assert!(ahead.handle(Request::Next).is_ok());
    // The same for a moment that was played ahead.
    let mut ahead = Ahead::new(Fragile(0));
    ahead.play();
    assert!(ahead.handle(Request::Next).is_err());
    assert!(ahead.handle(Request::Next).is_ok());
}

#[test]
fn a_crash_keeps_the_card_database() {
    let mut host = Durable::new(Arc::default());
    host.run(Request::Load(read("fpdb"))).unwrap();
    host.run(Request::Create(duel([true, false]))).unwrap();
    host.recover();
    assert!(host.run(Request::Next).is_err());
    assert!(host.run(Request::Create(duel([true, false]))).is_ok());
}

#[test]
fn nothing_works_before_there_is_a_database_or_a_match() {
    let mut host = MatchHost::new(Arc::default());
    assert!(host.create(duel([true, false])).is_err());
    assert!(host.load(b"no database").is_err());
    let mut host = self::host();
    for request in [
        Request::Next,
        Request::Reveal,
        Request::Concede,
        Request::Cancel,
        Request::Replay,
        Request::Answer(keep()),
    ] {
        assert!(host.run(request).is_err());
    }
}

#[test]
fn decks_are_checked() {
    let mut host = host();
    let good = duel([true, false]);
    assert!(host.valid("core-duel", &good.decks).unwrap());
    assert!(!host.valid("no-such-format", &good.decks).unwrap());
    let small = json!({ "main": [], "sideboard": [] });
    assert!(
        !host
            .valid("core-duel", &[good.decks[0].clone(), small.clone()])
            .unwrap()
    );
    assert!(!host.valid("core-duel", &[json!(3)]).unwrap());
    let reply = host
        .run(Request::InspectDeck {
            format: "core-duel".into(),
            deck: small.clone(),
        })
        .unwrap();
    let Reply::Data(report) = reply else {
        panic!("Expected a deck report")
    };
    assert_eq!(report["valid"], false);
    assert!(!report["errors"].as_array().unwrap().is_empty());
    let mut bad = good;
    bad.decks[1] = small;
    let error = host.create(bad).unwrap_err();
    assert!(
        error.starts_with("The deck of player 2 is not legal here: {"),
        "{error}"
    );
}

/// A match of computer players with as many of the format's decks as fit.
fn offer(host: &mut MatchHost, pack: &Value, format: &Value, turn: usize) -> Option<MatchRequest> {
    let id = format["id"].as_str()?;
    let pool = list(pack["byFormat"].get(id).unwrap_or(&pack["decks"]));
    let limit = |key: &str| usize::try_from(format[key].as_u64().unwrap()).unwrap();
    let seats = if id == "core-duel" {
        2
    } else {
        limit("max").min(pool.len())
    }
    .max(limit("min"));
    // The first raid seat always holds the schemes.
    let first = if id == "raid-boss" { 0 } else { turn };
    let decks: Vec<_> = (0..seats)
        .map(|i| pool[(first + i) % pool.len()]["deck"].clone())
        .collect();
    if !host.valid(id, &decks).unwrap() {
        return None;
    }
    let levels = [
        Difficulty::Adept,
        Difficulty::Apprentice,
        Difficulty::Archmage,
    ];
    Some(MatchRequest {
        format: id.to_owned(),
        seed: 40 + turn as u64,
        decks,
        seats: (0..seats)
            .map(|i| Seat {
                human: false,
                difficulty: levels[(i + turn) % 3],
            })
            .collect(),
        ..duel([false, false])
    })
}

/// Every match has its own seed and its own mix of decks and difficulties. `LUMEN_FORMATS`
/// picks some, separated by commas.
#[test]
#[ignore = "takes minutes: cargo test --release --lib finish -- --ignored"]
fn computer_players_finish_a_match_in_every_offered_format() {
    let pack = pack();
    let formats = host().load(&read("fpdb")).unwrap();
    let only = std::env::var("LUMEN_FORMATS").unwrap_or_default();
    let queue = Mutex::new(list(&formats["formats"]).iter().enumerate());
    let played = AtomicUsize::new(0);
    let play = || {
        let mut host = host();
        while let Some((turn, format)) = {
            let mut queue = queue.lock().unwrap();
            queue.next()
        } {
            let id = format["id"].as_str().unwrap();
            if !only.is_empty() && !only.split(',').any(|f| f == id) {
                continue;
            }
            let Some(request) = offer(&mut host, &pack, format, turn) else {
                println!("{} is not offered with these decks", format["id"]);
                continue;
            };
            let mut frame = host.create(request).unwrap();
            while frame.mode != Mode::Over {
                assert_eq!(frame.mode, Mode::Auto);
                frame = host.next().unwrap();
            }
            println!(
                "{} {} decisions, {}",
                format["id"], frame.decisions, frame.over
            );
            played.fetch_add(1, Ordering::Relaxed);
        }
    };
    // A match takes a while in a debug build.
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(play);
        }
    });
    let played = played.into_inner();
    assert!(played >= if only.is_empty() { 10 } else { 1 });
}

/// 32-bit FNV-1a, which `tools/parity.mjs` computes too.
fn digest(value: &Value) -> u32 {
    let step = |h: u32, b: u8| (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    value.to_string().bytes().fold(0x811c_9dc5, step)
}

/// Repeats matches of the web version, which `node tools/parity.mjs` records, and expects the
/// same frames to the last member.
#[test]
#[ignore = "run it with node tools/parity.mjs"]
fn the_same_game_as_the_web_version() {
    let Ok(path) = std::env::var("LUMEN_PARITY") else {
        println!("Nothing to compare. Run node tools/parity.mjs.");
        return;
    };
    let record: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let mut host = host();
    let mut frames = 0;
    for (n, game) in list(&record).iter().enumerate() {
        let request = crate::convert::match_request(&game["request"]).unwrap();
        for (i, step) in list(&game["steps"]).iter().enumerate() {
            let request = match step["op"].as_str().unwrap() {
                "create" => Request::Create(request.clone()),
                "next" => Request::Next,
                "answer" => Request::Answer(step["arg"].clone()),
                "legal" => Request::Legal(step["arg"].clone()),
                "cancel" => Request::Cancel,
                "reveal" => Request::Reveal,
                "concede" => Request::Concede,
                "replay" => Request::Replay,
                other => panic!("{other}"),
            };
            let got = match host.run(request) {
                Ok(Reply::Frame(frame)) => {
                    frames += 1;
                    let state = frame.view["stateHash"].clone();
                    let mode = frame.mode.name();
                    let members = frame.into_value();
                    let members = members.as_object().unwrap().iter();
                    let digests: serde_json::Map<_, _> = members
                        .map(|(name, value)| (name.clone(), digest(value).into()))
                        .collect();
                    json!({ "digests": digests, "state": state, "mode": mode })
                }
                Ok(Reply::Bytes(bytes)) => json!({ "digest": digest(&json!(bytes)) }),
                // Legality reports are recorded as they are.
                Ok(Reply::Data(report)) => report,
                Ok(other) => panic!("{other:?}"),
                Err(e) => json!({ "error": e }),
            };
            assert_eq!(
                got, step["result"],
                "match {n} ({}, seed {}), step {i}: {} {}",
                game["request"]["format"], game["request"]["seed"], step["op"], step["arg"]
            );
        }
    }
    println!("{} matches, {frames} equal frames", list(&record).len());
    assert!(frames > 0);
}

/// REQ-API-002: mode ids are opaque, and two abilities may use the same ones.
#[test]
fn chosen_modes_are_found_in_the_definition() {
    let list = |ids: &[&str]| {
        let modes: Vec<Value> = ids.iter().map(|id| json!({ "id": id })).collect();
        json!({"min": 1, "max": 1, "modes": modes})
    };
    let card = json!({"faces": [{"abilities": [
        {"id": "a", "modes": list(&["x", "y"])}, {"id": "b", "modes": list(&["y", "z", "x"])},
    ]}]});
    let places = |ability, id| crate::host::mode_places(&card, ability, &[id]);
    assert_eq!(places(Some("a"), "y"), [(1, 2)]);
    assert_eq!(places(Some("b"), "x"), [(2, 3)]);
    assert_eq!(places(None, "z"), [(1, 3)]);
    assert!(places(None, "x").is_empty());
}

/// REQ-API-002. The rest of the person's own turn is passed with one proposal.
#[test]
fn the_rest_of_the_own_turn_can_be_passed_at_once() {
    let mut request = duel([true, false]);
    request.preferences.auto_pass = false;
    let (mut host, mut now) = start(request);
    assert!(!now.can_pass_turn && host.run(Request::PassTurn).is_err());
    for _ in 0..200 {
        if now.can_pass_turn {
            break;
        }
        let answer = if now.pending["choiceType"] == "PRIORITY_ACTION" {
            json!("passPriority")
        } else {
            now.pending["defaultOnTimeout"].clone()
        };
        let next = host.answer(answer).unwrap();
        now = settle(&mut host, next);
    }
    assert!(now.can_pass_turn);
    assert_eq!(now.view["turnInfo"]["activePlayerId"], "PLAYER_1");
    let turn = now.view["turnInfo"]["turnNumber"].as_u64();
    now = host.pass_turn().unwrap();
    let mut events = std::mem::take(&mut now.events);
    while now.mode == Mode::Auto {
        now = host.next().unwrap();
        events.append(&mut now.events);
    }
    assert!(events.iter().any(|e| e["type"] == "ShortcutAppliedEvent"));
    // It ends with the turn, or earlier at a choice that is not a pass.
    assert!(
        now.mode == Mode::Over
            || now.view["turnInfo"]["turnNumber"].as_u64() > turn
            || now.pending["choiceType"] != "PRIORITY_ACTION"
    );
}
