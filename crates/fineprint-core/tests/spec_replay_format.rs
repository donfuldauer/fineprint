// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The `.fpreplay` file format and the recorded header (REQ-API-005; SRS 13.5, 13.2, 13.3):
//! round trip, determinism, header contents, `format_hash`, the definition map, the state-hash
//! checkpoints, explicit passes, and every decode check (a)-(f) of the brief. Black-box.

#[path = "spec_replay_support.rs"]
mod support;

use fineprint_core::api::{IRulesEngine, PriorityYieldConfig, YieldPoint};
use fineprint_core::format::{FirstTurnDrawRule, TimeoutPolicy};
use fineprint_core::replay::{
    FILE_EXTENSION, FORMAT_VERSION, MAGIC, MAX_ACTIONS, MAX_REPLAY_BYTES, ReplayAction,
    ReplayError, ReplayLog, format_hash,
};
use serde_json::{Value, json};
use support::*;

type FormatEdit = (
    &'static str,
    Box<dyn Fn(&mut fineprint_core::format::FormatConfig)>,
);
type TreeEdit = (&'static str, Box<dyn Fn(&mut Value)>);

fn short_log() -> ReplayLog {
    play_short(5, 3).log
}

/// REQ-API-005: the public constants have their pinned values.
#[test]
fn req_api_005_constants() {
    assert_eq!(FILE_EXTENSION, "fpreplay");
    assert_eq!(MAGIC, "fineprint.replay");
    assert_eq!(FORMAT_VERSION, 2);
    assert_eq!(MAX_REPLAY_BYTES, 64 * 1024 * 1024);
    assert_eq!(MAX_ACTIONS, 1_000_000);
}

/// REQ-API-005: `decode(encode(x)) == x`, `encode` is deterministic, and re-encoding the decoded
/// log gives the same bytes.
#[test]
fn req_api_005_round_trip_and_determinism() {
    for seed in [1u64, 2, 3] {
        let log = play_full(seed).log;
        let a = log.encode().expect("encode");
        let b = log.encode().expect("encode again");
        assert_eq!(a, b, "encode is deterministic");
        let back = ReplayLog::decode(&a).expect("decode");
        assert_eq!(back, log, "decode(encode(x)) == x");
        assert_eq!(back.encode().expect("re-encode"), a);
    }
    let g = play_full(9).log;
    assert_eq!(g.final_state_hash(), g.state_hashes.last().unwrap());
}

/// REQ-API-005: the header carries the four `engine_info()` values, the format with its hash,
/// and is not sandboxed (SRS 13.5, 13.3).
#[test]
fn req_api_005_header_equals_engine_info() {
    let p = play_short(1, 4);
    let info = p.rec.engine_info();
    let h = &p.log.header;
    assert_eq!(h.engine_version, info.engine_version);
    assert_eq!(h.rules_baseline, info.rules_baseline);
    assert_eq!(h.dsl_schema_version, info.dsl_schema_version);
    assert_eq!(h.prng_algorithm_id, info.prng_algorithm_id);
    assert_eq!(
        h.format,
        tiny_format(TimeoutPolicy::AutoPassThenDefaultChoice)
    );
    assert!(
        !h.sandboxed,
        "no sandbox command exists: sandboxed == false"
    );
    assert_eq!(p.log.seed, 1);
    assert_eq!(p.log.decks, cfg().decks);
    assert_eq!(p.log.starting_player, None);
}

/// REQ-API-005: the configured starting player is recorded.
#[test]
fn req_api_005_starting_player_recorded() {
    let mut c = cfg();
    c.starting_player = Some(P2);
    let p = play_with(c, 4, &[Step::Answer, Step::Answer], false);
    assert_eq!(p.log.starting_player, Some(P2));
    let back = ReplayLog::decode(&p.log.encode().unwrap()).unwrap();
    assert_eq!(back.starting_player, Some(P2));
}

/// REQ-API-005: `format_hash` is `sha256:` + sha256 of the RFC 8785 canonical JSON of the
/// serialized format, as computed independently here.
#[test]
fn req_api_005_format_hash_matches_independent_computation() {
    let p = play_short(1, 2);
    let f = &p.log.header.format;
    let want = expected_format_hash(f);
    assert_eq!(p.log.header.format_hash, want);
    assert_eq!(format_hash(f).unwrap(), want);
    assert!(is_format_hash(&want), "shape: {want}");
    // Across policies too.
    for pol in [
        TimeoutPolicy::AutoPass,
        TimeoutPolicy::AutoPassThenDefaultChoice,
        TimeoutPolicy::GameLoss,
    ] {
        let tf = tiny_format(pol);
        assert_eq!(format_hash(&tf).unwrap(), expected_format_hash(&tf));
    }
}

/// REQ-API-005: changing any one `FormatConfig` field changes the hash.
#[test]
fn req_api_005_format_hash_changes_with_each_field() {
    let base = tiny_format(TimeoutPolicy::AutoPassThenDefaultChoice);
    let h0 = format_hash(&base).unwrap();
    let edits: Vec<FormatEdit> = vec![
        ("format_id", Box::new(|f| f.format_id.push('x'))),
        ("rules_baseline", Box::new(|f| f.rules_baseline.push('x'))),
        ("deck.min_main", Box::new(|f| f.deck.min_main += 1)),
        ("deck.max_main", Box::new(|f| f.deck.max_main = None)),
        (
            "deck.max_sideboard",
            Box::new(|f| f.deck.max_sideboard += 1),
        ),
        ("deck.max_copies", Box::new(|f| f.deck.max_copies += 1)),
        (
            "deck.basic_land_exempt",
            Box::new(|f| f.deck.basic_land_exempt = !f.deck.basic_land_exempt),
        ),
        (
            "deck.enforce_color_identity",
            Box::new(|f| f.deck.enforce_color_identity = !f.deck.enforce_color_identity),
        ),
        ("players.min", Box::new(|f| f.players.min += 1)),
        ("players.max", Box::new(|f| f.players.max += 1)),
        ("players.teams", Box::new(|f| f.players.teams = Some(2))),
        (
            "players.shared_team_turns",
            Box::new(|f| f.players.shared_team_turns = !f.players.shared_team_turns),
        ),
        (
            "players.range_of_influence",
            Box::new(|f| f.players.range_of_influence = Some(3)),
        ),
        (
            "players.attack_multiple_players",
            Box::new(|f| f.players.attack_multiple_players = !f.players.attack_multiple_players),
        ),
        ("starting_life", Box::new(|f| f.starting_life += 1)),
        (
            "starting_hand_size",
            Box::new(|f| f.starting_hand_size += 1),
        ),
        (
            "mulligan.free_first_mulligan_multiplayer",
            Box::new(|f| {
                f.mulligan.free_first_mulligan_multiplayer =
                    !f.mulligan.free_first_mulligan_multiplayer;
            }),
        ),
        (
            "first_turn_draw_rule",
            Box::new(|f| {
                f.first_turn_draw_rule = if f.first_turn_draw_rule == FirstTurnDrawRule::AlwaysSkip
                {
                    FirstTurnDrawRule::NeverSkip
                } else {
                    FirstTurnDrawRule::AlwaysSkip
                };
            }),
        ),
        (
            "card_policy.allow_digital_only",
            Box::new(|f| f.card_policy.allow_digital_only = !f.card_policy.allow_digital_only),
        ),
        (
            "timeout_policy",
            Box::new(|f| f.timeout_policy = TimeoutPolicy::GameLoss),
        ),
        (
            "deck_lists_open",
            Box::new(|f| f.deck_lists_open = !f.deck_lists_open),
        ),
        ("ante", Box::new(|f| f.ante = !f.ante)),
        (
            "banlist_ref",
            Box::new(|f| f.banlist_ref = Some("test.ban".to_string())),
        ),
    ];
    for (name, edit) in &edits {
        let mut f = base.clone();
        edit(&mut f);
        assert_ne!(f, base, "edit {name} must change the format");
        assert_ne!(format_hash(&f).unwrap(), h0, "hash must change with {name}");
    }
    // Same format, same hash.
    assert_eq!(format_hash(&base.clone()).unwrap(), h0);
}

/// REQ-API-005, CR-076. Each distinct submitted card is pinned from the start,
/// including cards that appear only in a sideboard.
#[test]
fn req_api_005_pins_distinct_main_deck_and_sideboard_cards() {
    let lib = library();
    let p = play_short(2, 2);
    let keys: Vec<String> = p.log.header.definition_hashes.keys().cloned().collect();
    assert_eq!(keys, deck_ids());
    for (id, h) in &p.log.header.definition_hashes {
        assert_eq!(h, &by_id(&lib, id).definition_hash, "hash of {id}");
        assert!(!h.is_empty());
    }

    // A card shared by both decks counts once. Each seat has a distinct sideboard.
    let mut f = tiny_format(TimeoutPolicy::AutoPassThenDefaultChoice);
    f.deck.max_sideboard = 3;
    f.check().expect("format with a sideboard is valid");
    let mut d0 = deck(&SEAT0_DECK);
    d0.sideboard = deck(&[(ID_GREEN_4_4, 1)]).main;
    let mut d1 = deck(&[(ID_GREEN_2_2, 2), (ID_BLACK_2_1, 2), (ID_COLORLESS_2_2, 2)]);
    d1.sideboard = deck(&[(ID_WHITE_1_1, 1)]).main;
    let q = play_with(
        config_with(f, vec![d0, d1]),
        3,
        &[Step::Answer, Step::Answer],
        false,
    );
    let keys: Vec<&str> = q
        .log
        .header
        .definition_hashes
        .keys()
        .map(String::as_str)
        .collect();
    let mut want = vec![
        ID_GREEN_2_2,
        ID_RED_3_1,
        ID_BLUE_1_3,
        ID_BLACK_2_1,
        ID_COLORLESS_2_2,
    ];
    let sideboard = [ID_GREEN_4_4, ID_WHITE_1_1];
    want.extend(sideboard);
    want.sort_unstable();
    assert_eq!(keys, want);
    for id in want {
        assert_eq!(
            q.log.header.definition_hashes[id],
            by_id(&lib, id).definition_hash,
            "hash of {id}"
        );
    }
    // Removing a required pin leaves every recorded state hash intact.
    // Even the initial checkpoint must reject the incomplete header.
    for prefix in [Some(0), None] {
        let load = |log: &ReplayLog| {
            fineprint_core::replay::load_replay_log(&mut empty_engine(), log, &lib, prefix)
        };
        load(&q.log).expect("complete submitted deck pins");
        for id in sideboard {
            let mut incomplete = q.log.clone();
            incomplete
                .header
                .definition_hashes
                .remove(id)
                .expect("sideboard pin");
            assert!(
                load(&incomplete).is_err(),
                "accepted missing {id} at {prefix:?}"
            );
        }
    }
    assert_eq!(q.log.decks.len(), 2);
}

/// REQ-API-005: `state_hashes.len() == actions.len() + 1`, every entry well-shaped, and entry
/// `i` equals the omniscient hash read live after the i-th action.
#[test]
fn req_api_005_state_hashes_are_the_live_checkpoints() {
    for seed in [1u64, 7] {
        let p = play_full(seed);
        let l = &p.log;
        assert_eq!(l.state_hashes.len(), l.actions.len() + 1);
        assert!(l.state_hashes.iter().all(|h| is_state_hash(h)));
        assert_eq!(l.state_hashes, p.hashes, "checkpoints == live hashes");
        assert_eq!(l.actions.len(), p.results.len());
        assert_eq!(l.final_state_hash(), p.hashes.last().unwrap());
    }
}

/// REQ-API-005 (SRS 13.2 note): every pass is an explicit recorded answer; request ids count the
/// accepted answers; the recorded player is the chooser.
#[test]
fn req_api_005_passes_are_explicit_actions() {
    let p = play_full(3);
    let mut passes = 0;
    for (i, a) in p.log.actions.iter().enumerate() {
        match a {
            ReplayAction::Respond {
                player,
                request_id,
                response,
            } => {
                assert_eq!(
                    request_id.get(),
                    i as u64,
                    "request ids count accepted answers"
                );
                let req = p.pendings[i].as_ref().expect("a request was pending");
                assert_eq!(*player, req.chooser);
                assert_eq!(*request_id, req.request_id);
                assert_eq!(*response, scripted_answer(req));
                if *response == fineprint_core::choice::ChoiceResponse::PassPriority {
                    passes += 1;
                }
            }
            other => panic!("only answers expected in a scripted game, got {other:?}"),
        }
    }
    assert!(passes > 0, "the game contains passes, each recorded");
}

/// REQ-API-005: concession and timeout calls are recorded as their own actions.
#[test]
fn req_api_005_concede_and_timeout_actions() {
    let p = play_with(
        cfg(),
        2,
        &[Step::Answer, Step::Answer, Step::Concede(P2)],
        false,
    );
    assert_eq!(p.log.actions.len(), 3);
    assert_eq!(p.log.actions[2], ReplayAction::Concede { player: P2 });
    let q = play_with(cfg(), 2, &[Step::Answer, Step::TimeoutChooser], false);
    let chooser = q.pendings[1].as_ref().unwrap().chooser;
    assert_eq!(q.log.actions[1], ReplayAction::Timeout { player: chooser });
    assert_eq!(q.log.state_hashes.len(), 3);
}

/// REQ-API-005 (SRS 13.2 note): yield settings never change the exported log.
#[test]
fn req_api_005_yields_never_change_the_log() {
    // One run sets yields for both players before and during the game; the other never does.
    let plain = play_with(cfg(), 6, &vec![Step::Answer; 20], false);

    let mut rec = recorder();
    let s = rec.create_match(cfg(), 6).unwrap();
    for p in [P1, P2] {
        rec.set_player_yields(
            s,
            p,
            PriorityYieldConfig {
                auto_pass_until: Some(YieldPoint::EndOfTurn),
            },
        )
        .unwrap();
    }
    for i in 0..20 {
        let req = pending(&rec, s).expect("pending");
        respond(
            &mut rec,
            s,
            req.chooser,
            req.request_id,
            scripted_answer(&req),
        )
        .unwrap();
        if i == 7 {
            rec.set_player_yields(
                s,
                P1,
                PriorityYieldConfig {
                    auto_pass_until: Some(YieldPoint::OwnNextTurn),
                },
            )
            .unwrap();
        }
    }
    let with_yields = rec.export_replay_log(s).unwrap();
    assert_eq!(with_yields, plain.log);
    assert_eq!(with_yields.encode().unwrap(), plain.log.encode().unwrap());
    assert_eq!(with_yields.actions.len(), 20, "yields add no action");
}

/// REQ-API-005 (error path): `encode` enforces the semantic checks (f).
#[test]
fn req_api_005_encode_refuses_a_log_that_breaks_the_invariants() {
    let log = short_log();
    let mut few = log.clone();
    few.state_hashes.pop();
    assert!(matches!(few.encode(), Err(ReplayError::Malformed(_))));
    let mut many = log.clone();
    many.state_hashes.push(log.state_hashes[0].clone());
    assert!(matches!(many.encode(), Err(ReplayError::Malformed(_))));
    let mut upper = log.clone();
    upper.state_hashes[1] = format!("0x{}", "A".repeat(64));
    assert!(matches!(upper.encode(), Err(ReplayError::Malformed(_))));
    let mut nox = log.clone();
    nox.state_hashes[1] = "a".repeat(64);
    assert!(matches!(nox.encode(), Err(ReplayError::Malformed(_))));
    let mut fh = log.clone();
    fh.header.format_hash = "sha256:xyz".to_string();
    assert!(matches!(fh.encode(), Err(ReplayError::Malformed(_))));
    let mut ed = log.clone();
    ed.header
        .definition_hashes
        .insert("test.x".to_string(), String::new());
    assert!(matches!(ed.encode(), Err(ReplayError::Malformed(_))));
    // A wrong-but-well-formed format hash is not malformed (drift on load).
    let mut wrong = log.clone();
    wrong.header.format_hash = format!("sha256:{}", "0".repeat(64));
    let bytes = wrong
        .encode()
        .expect("a mismatching format hash still encodes");
    assert_eq!(ReplayLog::decode(&bytes).unwrap(), wrong);
}

// ---------------------------------------------------------------------------------------------
// Decode checks (a)-(f), hand-crafted bodies re-sealed with a valid trailer.

/// REQ-API-005 (a): more than `MAX_REPLAY_BYTES` -> `TooLarge{len, max}`.
#[test]
fn req_api_005_decode_too_large() {
    let big = vec![0u8; MAX_REPLAY_BYTES + 1];
    assert_eq!(
        ReplayLog::decode(&big),
        Err(ReplayError::TooLarge {
            len: MAX_REPLAY_BYTES + 1,
            max: MAX_REPLAY_BYTES
        })
    );
}

/// REQ-API-005 (b): fewer than 33 bytes or a wrong trailer -> `Malformed`.
#[test]
fn req_api_005_decode_short_and_wrong_trailer() {
    for n in 0..=32usize {
        assert!(is_malformed(&ReplayLog::decode(&vec![0u8; n])), "len {n}");
    }
    // 33 bytes with a valid trailer around a one-byte body that is not a log.
    assert!(is_malformed(&ReplayLog::decode(&seal_body(vec![0x80]))));
    assert!(is_malformed(&ReplayLog::decode(&seal_body(vec![0xc0]))));
    let enc = short_log().encode().unwrap();
    let mut bad = enc.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(is_malformed(&ReplayLog::decode(&bad)));
    let mut bad = enc.clone();
    let n = bad.len();
    bad[n - 32] ^= 0x80;
    assert!(is_malformed(&ReplayLog::decode(&bad)));
    // A trailer of the wrong content over an unchanged body.
    let mut other = enc[..enc.len() - 32].to_vec();
    other.extend_from_slice(&[7u8; 32]);
    assert!(is_malformed(&ReplayLog::decode(&other)));
}

/// REQ-API-005 (c): body not a map, or wrong/missing magic -> `Malformed` (before the version).
#[test]
fn req_api_005_decode_magic() {
    let enc = short_log().encode().unwrap();
    let wrong = edited(&enc, |v| v["magic"] = json!("fineprint.other"));
    assert!(is_malformed(&ReplayLog::decode(&wrong)));
    let wrong_both = edited(&enc, |v| {
        v["magic"] = json!("nope");
        v["formatVersion"] = json!(3);
    });
    assert!(
        is_malformed(&ReplayLog::decode(&wrong_both)),
        "magic before version"
    );
    let wrong_type = edited(&enc, |v| v["magic"] = json!(1));
    assert!(is_malformed(&ReplayLog::decode(&wrong_type)));
    for body in [
        json!([1, 2, 3]),
        json!("fineprint.replay"),
        json!(7),
        json!(null),
    ] {
        assert!(
            is_malformed(&ReplayLog::decode(&seal_value(&body))),
            "{body}"
        );
    }
    let nomagic = edited(&enc, |v| {
        v.as_object_mut().unwrap().remove("magic");
    });
    assert!(is_malformed(&ReplayLog::decode(&nomagic)));
}

/// REQ-API-005 (d): another `formatVersion` with the right magic -> `UnsupportedVersion(v)`.
#[test]
fn req_api_005_decode_unsupported_version() {
    let enc = short_log().encode().unwrap();
    for v in [1u64, 0, 3, 100, u64::from(u32::MAX)] {
        let bytes = edited(&enc, |t| t["formatVersion"] = json!(v));
        assert_eq!(
            ReplayLog::decode(&bytes),
            Err(ReplayError::UnsupportedVersion(v as u32)),
            "version {v}"
        );
    }
    // A future version may change everything else; the version is reported first.
    let future = edited(&enc, |t| {
        t["formatVersion"] = json!(3);
        t["unknownFutureMember"] = json!(1);
    });
    assert_eq!(
        ReplayLog::decode(&future),
        Err(ReplayError::UnsupportedVersion(3))
    );
    // Version 2 decodes.
    let same = edited(&enc, |_| {});
    assert!(ReplayLog::decode(&same).is_ok());
}

/// REQ-API-005 (e): unknown members at any level are refused.
#[test]
fn req_api_005_decode_unknown_members() {
    let enc = play_short(1, 2).log.encode().unwrap();
    let top = edited(&enc, |v| v["extra"] = json!(1));
    assert!(is_malformed(&ReplayLog::decode(&top)));
    let header = edited(&enc, |v| v["header"]["extra"] = json!("x"));
    assert!(is_malformed(&ReplayLog::decode(&header)));
    let format = edited(&enc, |v| v["header"]["format"]["extra"] = json!("x"));
    assert!(is_malformed(&ReplayLog::decode(&format)));
    let action = edited(&enc, |v| {
        v["actions"][0]["respond"]["extra"] = json!(0);
    });
    assert!(is_malformed(&ReplayLog::decode(&action)));
    let action_tag = edited(&enc, |v| {
        v["actions"][0] = json!({"mystery": {"player": 1}});
    });
    assert!(is_malformed(&ReplayLog::decode(&action_tag)));
    let two_tags = edited(&enc, |v| {
        v["actions"][0] = json!({"concede": {"player": 1}, "timeout": {"player": 2}});
    });
    assert!(is_malformed(&ReplayLog::decode(&two_tags)));
}

/// REQ-API-005 (e): every missing member (top level and header) -> `Malformed`.
#[test]
fn req_api_005_decode_missing_members() {
    let enc = play_short(1, 2).log.encode().unwrap();
    for key in [
        "magic",
        "formatVersion",
        "header",
        "seed",
        "decks",
        "startingPlayer",
        "actions",
        "stateHashes",
    ] {
        let bytes = edited(&enc, |v| {
            v.as_object_mut().unwrap().remove(key);
        });
        assert!(is_malformed(&ReplayLog::decode(&bytes)), "missing {key}");
    }
    for key in [
        "engineVersion",
        "rulesBaseline",
        "dslSchemaVersion",
        "prngAlgorithmId",
        "format",
        "formatHash",
        "definitionHashes",
        "sandboxed",
    ] {
        let bytes = edited(&enc, |v| {
            v["header"].as_object_mut().unwrap().remove(key);
        });
        assert!(
            is_malformed(&ReplayLog::decode(&bytes)),
            "missing header.{key}"
        );
    }
    let nopl = edited(&enc, |v| {
        v["actions"][0]["respond"]
            .as_object_mut()
            .unwrap()
            .remove("player");
    });
    assert!(is_malformed(&ReplayLog::decode(&nopl)));
}

/// REQ-API-005 (e): wrong types anywhere -> `Malformed`.
#[test]
fn req_api_005_decode_wrong_types() {
    let enc = play_short(1, 2).log.encode().unwrap();
    let cases: Vec<TreeEdit> = vec![
        ("seed string", Box::new(|v| v["seed"] = json!("1"))),
        ("seed negative", Box::new(|v| v["seed"] = json!(-1))),
        ("seed null", Box::new(|v| v["seed"] = json!(null))),
        ("actions map", Box::new(|v| v["actions"] = json!({}))),
        ("actions number", Box::new(|v| v["actions"] = json!(3))),
        ("decks number", Box::new(|v| v["decks"] = json!(1))),
        ("decks map", Box::new(|v| v["decks"] = json!({"main": []}))),
        (
            "stateHashes number",
            Box::new(|v| v["stateHashes"] = json!(5)),
        ),
        (
            "stateHashes entry number",
            Box::new(|v| v["stateHashes"][0] = json!(5)),
        ),
        ("header array", Box::new(|v| v["header"] = json!([]))),
        ("header null", Box::new(|v| v["header"] = json!(null))),
        (
            "sandboxed string",
            Box::new(|v| v["header"]["sandboxed"] = json!("no")),
        ),
        (
            "sandboxed number",
            Box::new(|v| v["header"]["sandboxed"] = json!(0)),
        ),
        (
            "engineVersion number",
            Box::new(|v| v["header"]["engineVersion"] = json!(1)),
        ),
        (
            "format string",
            Box::new(|v| v["header"]["format"] = json!("core-duel")),
        ),
        (
            "definitionHashes array",
            Box::new(|v| v["header"]["definitionHashes"] = json!([])),
        ),
        (
            "definitionHashes value number",
            Box::new(|v| {
                let k = v["header"]["definitionHashes"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .next()
                    .unwrap()
                    .clone();
                v["header"]["definitionHashes"][k] = json!(1);
            }),
        ),
        (
            "startingPlayer string",
            Box::new(|v| v["startingPlayer"] = json!("1")),
        ),
        (
            "action player string",
            Box::new(|v| v["actions"][0]["respond"]["player"] = json!("1")),
        ),
        (
            "action requestId negative",
            Box::new(|v| v["actions"][0]["respond"]["requestId"] = json!(-1)),
        ),
        (
            "action response number",
            Box::new(|v| v["actions"][0]["respond"]["response"] = json!(5)),
        ),
        (
            "action response unknown variant",
            Box::new(|v| v["actions"][0]["respond"]["response"] = json!("noSuchResponse")),
        ),
        ("action null", Box::new(|v| v["actions"][0] = json!(null))),
        (
            "action string",
            Box::new(|v| v["actions"][0] = json!("concede")),
        ),
    ];
    for (name, edit) in &cases {
        let bytes = edited(&enc, |v| edit(v));
        assert!(is_malformed(&ReplayLog::decode(&bytes)), "{name}");
    }
}

/// REQ-API-005 (e): bytes after the value inside the body (before the trailer) -> `Malformed`.
#[test]
fn req_api_005_decode_trailing_bytes_inside_body() {
    let enc = play_short(1, 2).log.encode().unwrap();
    for extra in [vec![0xc0u8], vec![0u8; 5], vec![0x80]] {
        let mut body = enc[..enc.len() - 32].to_vec();
        body.extend_from_slice(&extra);
        assert!(is_malformed(&ReplayLog::decode(&seal_body(body))));
    }
}

/// REQ-API-005 (f): semantic checks -> `Malformed`; a mismatching `formatHash` is not.
#[test]
fn req_api_005_decode_semantic_checks() {
    let log = play_short(1, 3).log;
    let enc = log.encode().unwrap();
    let hashes = log.state_hashes.clone();

    let short = edited(&enc, |v| {
        v["stateHashes"].as_array_mut().unwrap().pop();
    });
    assert!(is_malformed(&ReplayLog::decode(&short)), "one hash too few");
    let long = edited(&enc, |v| {
        v["stateHashes"]
            .as_array_mut()
            .unwrap()
            .push(json!(hashes[0]));
    });
    assert!(is_malformed(&ReplayLog::decode(&long)), "one hash too many");
    let none = edited(&enc, |v| v["stateHashes"] = json!([]));
    assert!(is_malformed(&ReplayLog::decode(&none)));
    let extra_action = edited(&enc, |v| {
        v["actions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"concede": {"player": 1}}));
    });
    assert!(is_malformed(&ReplayLog::decode(&extra_action)));

    let bad_hashes = [
        format!("0x{}", "A".repeat(64)),
        format!("0x{}{}", "a".repeat(63), "G"),
        hashes[1].trim_start_matches("0x").to_string(),
        format!("0x{}", "a".repeat(63)),
        format!("0x{}", "a".repeat(65)),
        format!("0X{}", "a".repeat(64)),
        String::new(),
        format!("0x{}", "é".repeat(32)),
    ];
    for bad in &bad_hashes {
        for idx in [0usize, 1, hashes.len() - 1] {
            let bytes = edited(&enc, |v| v["stateHashes"][idx] = json!(bad));
            assert!(is_malformed(&ReplayLog::decode(&bytes)), "{bad:?} at {idx}");
        }
    }

    let bad_format_hashes = [
        "sha256:xyz".to_string(),
        String::new(),
        format!("sha256:{}", "A".repeat(64)),
        "a".repeat(64),
        format!("sha256:{}", "a".repeat(63)),
        format!("sha1:{}", "a".repeat(64)),
    ];
    for bad in &bad_format_hashes {
        let bytes = edited(&enc, |v| v["header"]["formatHash"] = json!(bad));
        assert!(
            is_malformed(&ReplayLog::decode(&bytes)),
            "formatHash {bad:?}"
        );
    }
    // A well-formed `formatHash` that does not match the format is NOT malformed.
    let mismatched = format!("sha256:{}", "0".repeat(64));
    let ok = edited(&enc, |v| v["header"]["formatHash"] = json!(mismatched));
    let decoded = ReplayLog::decode(&ok).expect("mismatching format hash decodes");
    assert_eq!(decoded.header.format_hash, mismatched);

    let key = log.header.definition_hashes.keys().next().unwrap().clone();
    let empty_value = edited(&enc, |v| v["header"]["definitionHashes"][&key] = json!(""));
    assert!(is_malformed(&ReplayLog::decode(&empty_value)));
    let empty_key = edited(&enc, |v| {
        v["header"]["definitionHashes"][""] = json!("sha256:ab")
    });
    assert!(is_malformed(&ReplayLog::decode(&empty_key)));
}

/// REQ-API-005: every single-byte flip of a short real log, every truncation, and one appended
/// byte is refused.
#[test]
fn req_api_005_every_flip_truncation_and_append_is_refused() {
    let enc = short_log().encode().unwrap();
    assert!(ReplayLog::decode(&enc).is_ok());
    for i in 0..enc.len() {
        for mask in [0x01u8, 0xff] {
            let mut b = enc.clone();
            b[i] ^= mask;
            assert!(
                ReplayLog::decode(&b).is_err(),
                "flip byte {i} mask {mask:#x}"
            );
        }
    }
    for n in 0..enc.len() {
        assert!(ReplayLog::decode(&enc[..n]).is_err(), "truncated to {n}");
    }
    for extra in [0u8, 0xc0, 0xff] {
        let mut b = enc.clone();
        b.push(extra);
        assert!(ReplayLog::decode(&b).is_err(), "appended {extra:#x}");
    }
}

/// REQ-API-005: the error type is a std error with a non-empty `Display`.
#[test]
fn req_api_005_decode_errors_display() {
    assert_std_error::<ReplayError>();
    let e = ReplayLog::decode(&[1, 2, 3]).unwrap_err();
    assert!(!e.to_string().is_empty());
}
