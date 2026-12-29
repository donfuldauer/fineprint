// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The match host without Godot: privacy, take-backs, shared devices, and the same game as the
//! web version. They need `shared/data`, which `node tools/sync.mjs` fills.

use crate::{
    ahead::{Ahead, Durable, Host},
    bot::Difficulty,
    host::{Frame, MatchHost, MatchRequest, Mode, Preferences, Reply, Request, Seat, list},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../shared/data/lumen");

fn read(extension: &str) -> Vec<u8> {
    let path = format!("{DATA}.{extension}");
    fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}. Run node tools/sync.mjs first."))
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
        preferences: Preferences {
            auto_pass: true,
            auto_tap: true,
        },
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
    assert!(!host.legal(keep()).unwrap());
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
    assert!(host.legal(keep()).unwrap());
    let next = host.answer(keep()).unwrap();
    closed(&settle(&mut host, next));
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
        let frame = now.into_value();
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
                Ok(Reply::Flag(yes)) => json!(yes),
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
