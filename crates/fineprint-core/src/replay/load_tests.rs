// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of drift detection and strict replay (REQ-API-005).

use fineprint_base::ids::PlayerId;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

use super::derived::{derived_id, is_derived_id};
use super::test_support::{
    BLUE, GREEN, P1, P2, RED, changed, config, deck_of, defs, recorded, scripted,
};
use super::{
    DriftEntry, DriftReport, ReplayAction, ReplayError, ReplayLoadResult, ReplayLog,
    load_replay_log,
};
use crate::api::{
    ApiError, ForkOptions, IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine,
};
use crate::choice::{ChoicePayload, ChoiceResponse, RequestId};
use crate::format::{DeckEntry, TimeoutPolicy};
use crate::sandbox::{SandboxCommand, SandboxRequest};

/// A recorded game played to its end.
fn full() -> ReplayLog {
    let (_, _, log) = recorded(10_000, 21);
    assert!(log.actions.len() > 10, "{}", log.actions.len());
    log
}

/// Whether `engine` was left untouched: no session, no definition.
fn untouched(engine: &RulesEngine) -> bool {
    engine.get_pending_choice(MatchSessionId(1)) == Err(ApiError::UnknownSession)
        && engine.coverage().cards_total == 0
}

/// REQ-API-005: a recorded game replays to the identical final hash, also after encode and
/// decode, on ten fresh engines, with identical results each time (R3).
#[test]
fn req_api_005_replay_reaches_identical_final_hash() {
    let (rec, id, log) = recorded(10_000, 21);
    let live = rec.get_omniscient_state(id).expect("state").state_hash;
    assert_eq!(log.final_state_hash(), live);
    let decoded = ReplayLog::decode(&log.encode().expect("encodes")).expect("decodes");
    assert_eq!(decoded, log);
    let mut first: Option<ReplayLoadResult> = None;
    for _ in 0..10 {
        let mut engine = RulesEngine::new();
        let result = load_replay_log(&mut engine, &decoded, &defs(), None).expect("replays");
        assert!(result.drift.is_empty());
        assert_eq!(result.session, Some(MatchSessionId(1)));
        assert_eq!(result.applied_actions, log.actions.len());
        assert_eq!(result.state_hash.as_deref(), Some(live.as_str()));
        assert_eq!(
            engine.serialize_state(MatchSessionId(1)),
            rec.serialize_state(id)
        );
        match &first {
            Some(f) => assert_eq!(f, &result),
            None => first = Some(result),
        }
    }
}

/// REQ-API-005: `up_to_action_index` None, 0, middle, last and last + 1.
#[test]
fn req_api_005_up_to_action_index() {
    let log = full();
    let len = log.actions.len();
    for (up_to, applied) in [
        (None, len),
        (Some(0), 0),
        (Some(len / 2), len / 2),
        (Some(len), len),
    ] {
        let mut engine = RulesEngine::new();
        let r = load_replay_log(&mut engine, &log, &defs(), up_to).expect("replays");
        assert_eq!(r.applied_actions, applied);
        assert_eq!(
            r.state_hash.as_deref(),
            Some(log.state_hashes[applied].as_str())
        );
        assert!(r.session.is_some());
    }
    let mut engine = RulesEngine::new();
    assert_eq!(
        load_replay_log(&mut engine, &log, &defs(), Some(len + 1)),
        Err(ReplayError::IndexOutOfRange {
            index: len + 1,
            len
        })
    );
    // Checked before drift.
    let mut drifted = log.clone();
    drifted.header.engine_version = "9.9.9".to_owned();
    assert_eq!(
        load_replay_log(&mut engine, &drifted, &defs(), Some(len + 1)),
        Err(ReplayError::IndexOutOfRange {
            index: len + 1,
            len
        })
    );
    assert!(untouched(&engine));
}

/// Loads `log` with `database` on a fresh engine and expects exactly `entries` and an
/// untouched engine.
fn expect_drift(
    log: &ReplayLog,
    database: &[fineprint_dsl::card::CardDefinitionDSL],
    entries: Vec<DriftEntry>,
) {
    let mut engine = RulesEngine::new();
    let r = load_replay_log(&mut engine, log, database, None).expect("loads");
    assert_eq!(
        r,
        ReplayLoadResult {
            drift: DriftReport { entries },
            session: None,
            applied_actions: 0,
            state_hash: None,
            unconfirmed_definitions: Vec::new(),
        }
    );
    assert!(untouched(&engine));
}

/// REQ-API-005: each drift kind produces exactly its entry, refuses strict replay and leaves
/// the engine untouched; all kinds together come in the documented order.
#[test]
fn req_api_005_drift_entries() {
    let (rec, _, log) = recorded(6, 4);
    let info = rec.engine_info();
    let current = defs();
    let hash_of = |id: &str| {
        current
            .iter()
            .find(|d| d.card_def_id == id)
            .expect("fixture")
            .definition_hash
            .clone()
    };
    let mut l = log.clone();
    l.header.engine_version = "0.0.1-old".to_owned();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::EngineVersion {
            recorded: "0.0.1-old".to_owned(),
            current: info.engine_version.clone(),
        }],
    );
    let mut l = log.clone();
    l.header.rules_baseline = "CR-OLD".to_owned();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::RulesBaseline {
            recorded: "CR-OLD".to_owned(),
            current: info.rules_baseline.clone(),
        }],
    );
    let mut l = log.clone();
    l.header.dsl_schema_version = "0.1.0".to_owned();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::DslSchemaVersion {
            recorded: "0.1.0".to_owned(),
            current: info.dsl_schema_version.clone(),
        }],
    );
    let mut l = log.clone();
    l.header.prng_algorithm_id = "other-prng".to_owned();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::PrngAlgorithm {
            recorded: "other-prng".to_owned(),
            current: info.prng_algorithm_id.clone(),
        }],
    );
    let mut l = log.clone();
    let stale = format!("sha256:{}", "0".repeat(64));
    l.header.format_hash = stale.clone();
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::FormatHash {
            recorded: stale.clone(),
            computed: log.header.format_hash.clone(),
        }],
    );
    // The format edited without its hash.
    let mut l = log.clone();
    l.header.format.starting_life = 7;
    let computed = super::format_hash(&l.header.format).expect("hash");
    expect_drift(
        &l,
        &current,
        vec![DriftEntry::FormatHash {
            recorded: log.header.format_hash.clone(),
            computed,
        }],
    );
    // A changed definition.
    let green2 = changed(GREEN);
    let swapped: Vec<_> = defs()
        .into_iter()
        .map(|d| {
            if d.card_def_id == GREEN {
                green2.clone()
            } else {
                d
            }
        })
        .collect();
    expect_drift(
        &log,
        &swapped,
        vec![DriftEntry::DefinitionChanged {
            card_def_id: GREEN.to_owned(),
            recorded: hash_of(GREEN),
            loaded: green2.definition_hash.clone(),
        }],
    );
    // A missing definition.
    let without_red: Vec<_> = defs()
        .into_iter()
        .filter(|d| d.card_def_id != RED)
        .collect();
    expect_drift(
        &log,
        &without_red,
        vec![DriftEntry::DefinitionMissing {
            card_def_id: RED.to_owned(),
            recorded: hash_of(RED),
        }],
    );
    // Everything at once, in order.
    let mut l = log.clone();
    l.header.engine_version = "a".to_owned();
    l.header.rules_baseline = "b".to_owned();
    l.header.dsl_schema_version = "c".to_owned();
    l.header.prng_algorithm_id = "d".to_owned();
    l.header.format_hash = stale.clone();
    let only_blue: Vec<_> = vec![green2.clone()]
        .into_iter()
        .chain(defs().into_iter().filter(|d| d.card_def_id == BLUE))
        .collect();
    let mut engine = RulesEngine::new();
    let r = load_replay_log(&mut engine, &l, &only_blue, None).expect("loads");
    let kinds: Vec<&str> = r
        .drift
        .entries
        .iter()
        .map(|e| match e {
            DriftEntry::EngineVersion { .. } => "engine",
            DriftEntry::RulesBaseline { .. } => "baseline",
            DriftEntry::DslSchemaVersion { .. } => "dsl",
            DriftEntry::PrngAlgorithm { .. } => "prng",
            DriftEntry::FormatHash { .. } => "format",
            DriftEntry::DefinitionChanged { card_def_id, .. } => {
                assert_eq!(card_def_id, GREEN);
                "changed"
            }
            DriftEntry::DefinitionMissing { card_def_id, .. } => {
                assert_eq!(card_def_id, RED);
                "missing"
            }
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "engine", "baseline", "dsl", "prng", "format", "changed", "missing"
        ]
    );
    assert!(r.drift.to_string().contains("missing from the database"));
    assert!(untouched(&engine));
    // The exact pinned database, plus an extra definition the log does not name: no drift.
    let mut engine = RulesEngine::new();
    let mut db = defs();
    let mut extra = db[0].clone();
    extra.card_def_id = "test.extra".into();
    db.push(extra.seal().unwrap());
    let r = load_replay_log(&mut engine, &log, &db, None).expect("replays");
    assert!(r.drift.is_empty());
    assert_eq!(r.drift.to_string(), "no drift");
    assert_eq!(r.state_hash.as_deref(), Some(log.final_state_hash()));
}

/// REQ-API-005, R11: a tampered definition in the database is refused by the engine.
#[test]
fn req_api_005_database_rejected() {
    let log = full();
    let mut tampered = defs();
    let blue = tampered
        .iter_mut()
        .find(|d| d.card_def_id == BLUE)
        .expect("fixture");
    blue.faces[0].name.push('x');
    let mut engine = RulesEngine::new();
    match load_replay_log(&mut engine, &log, &tampered, None) {
        Err(ReplayError::DatabaseRejected(issues)) => {
            assert_eq!(issues.len(), 1);
            assert_eq!(issues[0].card_def_id, BLUE);
        }
        other => panic!("{other:?}"),
    }
    assert!(untouched(&engine));
}

/// REQ-API-005: a tampered checkpoint is `Diverged` at its index; a tampered action is
/// `ActionRejected` or `Diverged`; a log the engine cannot create is `Api`; an invalid log is
/// `Malformed`.
#[test]
fn req_api_005_divergence_and_rejection() {
    let log = full();
    let other = format!("0x{}", "1".repeat(64));
    for at in [0, 1, log.actions.len()] {
        let mut l = log.clone();
        l.state_hashes[at] = other.clone();
        let mut engine = RulesEngine::new();
        assert_eq!(
            load_replay_log(&mut engine, &l, &defs(), None),
            Err(ReplayError::Diverged {
                applied: at,
                expected: other.clone(),
                actual: log.state_hashes[at].clone(),
            })
        );
        assert!(untouched(&engine));
    }
    // A checkpoint beyond `up_to` is not checked.
    let mut l = log.clone();
    l.state_hashes[3] = other.clone();
    let mut engine = RulesEngine::new();
    assert!(load_replay_log(&mut engine, &l, &defs(), Some(2)).is_ok());
    // A stale request id.
    let mut l = log.clone();
    if let ReplayAction::Respond { request_id, .. } = &mut l.actions[2] {
        *request_id = RequestId::new(request_id.get() + 50);
    } else {
        panic!("action 2 is an answer");
    }
    let mut engine = RulesEngine::new();
    assert_eq!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::ActionRejected {
            index: 2,
            error: ApiError::StaleRequest
        })
    );
    // A concession inserted: accepted by the engine, then the checkpoint differs.
    let mut l = log.clone();
    l.actions[3] = ReplayAction::Concede { player: P2 };
    let mut engine = RulesEngine::new();
    assert!(matches!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::Diverged { applied: 4, .. })
    ));
    // A timeout by the wrong player.
    let mut l = log.clone();
    let chooser = match &l.actions[1] {
        ReplayAction::Respond { player, .. } => *player,
        _ => panic!("action 1 is an answer"),
    };
    l.actions[1] = ReplayAction::Timeout {
        player: if chooser == P1 { P2 } else { P1 },
    };
    let mut engine = RulesEngine::new();
    assert_eq!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::ActionRejected {
            index: 1,
            error: ApiError::NoPendingChoice
        })
    );
    // An illegal response.
    let mut l = log.clone();
    if let ReplayAction::Respond { response, .. } = &mut l.actions[0] {
        *response = ChoiceResponse::Yes;
    }
    let mut engine = RulesEngine::new();
    assert!(matches!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::ActionRejected { index: 0, .. })
    ));
    // The match cannot be created (one deck only).
    let mut l = log.clone();
    l.decks.pop();
    let mut engine = RulesEngine::new();
    assert_eq!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::Api(ApiError::UnsupportedPlayerCount))
    );
    // A structurally invalid log.
    let mut l = log;
    l.state_hashes.pop();
    let mut engine = RulesEngine::new();
    assert!(matches!(
        load_replay_log(&mut engine, &l, &defs(), None),
        Err(ReplayError::Malformed(_))
    ));
    assert!(untouched(&engine));
}

// REQ-API-005. Both instantiated cards and sideboard-only validation inputs are pinned.
#[test]
fn req_api_005_incomplete_pins_are_transactional() {
    let (_, _, log) = recorded(4, 13);
    for missing in [GREEN, BLUE] {
        let mut bad = log.clone();
        assert!(bad.header.definition_hashes.remove(missing).is_some());
        for prefix in [Some(0), None] {
            let mut engine = RulesEngine::new();
            assert!(matches!(
                engine.load_replay_log(&bad, &defs(), prefix),
                Err(ReplayError::Malformed(_))
            ));
            assert!(untouched(&engine));
            assert_eq!(
                engine
                    .load_replay_log(&log, &defs(), prefix)
                    .unwrap()
                    .session,
                Some(MatchSessionId(1))
            );
        }
    }
}

// REQ-API-005. CR 201.4, 702.106a. Additional names can change a pending default.
#[test]
fn req_api_005_prefix_pins_name_catalog() {
    use super::test_support::{config, engine};
    let mut cfg = config(crate::format::TimeoutPolicy::AutoPass);
    cfg.format.format_id = "intrigue".into();
    cfg.decks[1].sideboard.clear();
    let mut e = engine();
    let id = e.create_match(cfg, 11).unwrap();
    let log = e.export_replay_log(id).unwrap();
    assert!(log.header.definition_hashes.contains_key(BLUE));
    let mut db = defs();
    let mut extra = db[0].clone();
    extra.card_def_id = "test.extra".into();
    extra.faces[0].name = "A".into();
    db.push(extra.seal().unwrap());
    let mut fresh = RulesEngine::new();
    assert!(matches!(
        fresh.load_replay_log(&log, &db, Some(0)),
        Err(ReplayError::Malformed(_))
    ));
    assert!(untouched(&fresh));
    assert!(
        fresh
            .load_replay_log(&log, &defs(), Some(0))
            .unwrap()
            .session
            .is_some()
    );
}

// ---------------------------------------------------------------------------------------------
// Derived definitions (#424)
// ---------------------------------------------------------------------------------------------

/// A free card `id` of type `kind` with `ability`.
fn free_card(id: &str, kind: &str, ability: Value) -> CardDefinitionDSL {
    let mut def = defs().remove(0);
    def.card_def_id = id.to_owned();
    let face = &mut def.faces[0];
    face.name = id.to_owned();
    face.card_types = vec![kind.to_owned()];
    face.subtypes.clear();
    face.power = None;
    face.toughness = None;
    face.mana_cost = ManaCostDSL::parse("{0}").ok();
    face.abilities = serde_json::from_value(json!([ability])).expect("ability");
    def.seal().expect("seals")
}

/// A free sorcery `id` with `effect`.
fn sorcery(id: &str, effect: Value) -> CardDefinitionDSL {
    let run = json!({"kind":"SPELL","abilityId":"run","effect":[effect]});
    free_card(id, "Sorcery", run)
}

/// The ids of the two token makers.
const ONE: &str = "test.maker_one";
const TWO: &str = "test.maker_two";

/// A sorcery that creates an inline creature token with `power`.
pub(super) fn maker(id: &str, power: i64) -> CardDefinitionDSL {
    let inline = json!({"name":"Thing","cardTypes":["Creature"],"power":power,"toughness":1});
    let count = json!({"LITERAL":1});
    sorcery(
        id,
        json!({"op":"CREATE_TOKEN","count":count,"inline":inline}),
    )
}

/// Two makers of different tokens.
pub(super) fn makers() -> Vec<CardDefinitionDSL> {
    vec![maker(ONE, 1), maker(TWO, 2)]
}

/// Player 1 plays the first of `cards` and player 2 the last.
pub(super) fn token_config(cards: &[CardDefinitionDSL]) -> MatchConfig {
    let mut c = config(TimeoutPolicy::AutoPassThenDefaultChoice);
    c.decks = [&cards[0], &cards[cards.len() - 1]]
        .map(|d| deck_of(&d.card_def_id, 5))
        .to_vec();
    c
}

/// Up to `steps` answers that cast or activate whatever is offered.
pub(super) fn play_all<E: IRulesEngine>(e: &mut E, id: MatchSessionId, steps: usize) {
    for _ in 0..steps {
        let Some((player, action)) = scripted(e, id) else {
            break;
        };
        let PlayerAction::Respond {
            request_id,
            mut response,
        } = action;
        let pending = e.get_pending_choice(id).expect("session").expect("pending");
        if let ChoicePayload::PriorityAction { actions, .. } = pending.payload
            && let Some(offered) = actions.into_iter().find(|a| {
                matches!(
                    a,
                    ChoiceResponse::InitiateCast { .. } | ChoiceResponse::Activate { .. }
                )
            })
        {
            response = offered;
        }
        let action = PlayerAction::Respond {
            request_id,
            response,
        };
        e.submit_action(id, player, action).expect("answer");
    }
}

/// An engine with `cards` on which a match was played for `steps` answers.
fn token_match(cards: &[CardDefinitionDSL], steps: usize) -> (RulesEngine, MatchSessionId) {
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(cards.to_vec());
    assert!(report.rejected.is_empty(), "{report:?}");
    let id = e.create_match(token_config(cards), 7).expect("match");
    play_all(&mut e, id, steps);
    (e, id)
}

/// The ids in the header of `log` that are not in `database`.
pub(super) fn unknown_ids(log: &ReplayLog, database: &[CardDefinitionDSL]) -> Vec<String> {
    let known = |id: &String| database.iter().any(|d| d.card_def_id == *id);
    let ids = log.header.definition_hashes.keys();
    ids.filter(|id| !known(id)).cloned().collect()
}

/// The makers and the log of a match in which both tokens were created.
fn token_log() -> (Vec<CardDefinitionDSL>, ReplayLog) {
    let cards = makers();
    let (e, id) = token_match(&cards, 60);
    let log = e.export_replay_log(id).expect("export");
    assert_eq!(unknown_ids(&log, &cards).len(), 2);
    (cards, log)
}

/// Loads `log` on a fresh engine that must stay untouched if the load is refused.
fn load(
    log: &ReplayLog,
    database: &[CardDefinitionDSL],
    up_to: Option<usize>,
) -> Result<ReplayLoadResult, ReplayError> {
    let mut engine = RulesEngine::new();
    let result = load_replay_log(&mut engine, log, database, up_to);
    if !matches!(&result, Ok(r) if r.session.is_some()) {
        assert!(untouched(&engine));
    }
    result
}

fn missing(id: &str, recorded: &str) -> DriftEntry {
    DriftEntry::DefinitionMissing {
        card_def_id: id.to_owned(),
        recorded: recorded.to_owned(),
    }
}

fn differs(id: &str, recorded: &str, loaded: &str) -> DriftEntry {
    DriftEntry::DefinitionChanged {
        card_def_id: id.to_owned(),
        recorded: recorded.to_owned(),
        loaded: loaded.to_owned(),
    }
}

/// REQ-API-005: an id is derived only if it is `inline.` and 64 lowercase hex digits.
#[test]
fn req_api_005_derived_id_format() {
    let hash = "0123456789abcdef".repeat(4);
    assert_eq!(derived_id(&hash), format!("inline.{hash}"));
    assert!(is_derived_id(&derived_id(&hash)));
    let content = defs()[0].compute_hash().expect("hash");
    assert!(is_derived_id(&derived_id(&content)));
    for bad in malformed_ids() {
        assert!(!is_derived_id(&bad), "{bad}");
    }
}

/// Ids that are almost derived ones.
fn malformed_ids() -> Vec<String> {
    let ok = "a".repeat(64);
    let mut ids = vec!["inline".to_owned(), ok.clone()];
    ids.extend(
        [
            String::new(),
            "a".repeat(63),
            "a".repeat(65),
            "A".repeat(64),
            format!("{}g", "a".repeat(63)),
            // 64 bytes that are not all ASCII.
            format!("{}\u{e9}", "a".repeat(62)),
            format!(" {}", "a".repeat(63)),
        ]
        .map(|suffix| format!("inline.{suffix}")),
    );
    ids.push(format!("Inline.{ok}"));
    ids.push(format!("x.inline.{ok}"));
    ids
}

/// REQ-API-005: the log of a match that created inline tokens, an army, an ally or token copies
/// loads with the definitions the match was opened with, also after encode and decode, and the
/// loaded match exports the same log.
#[test]
fn req_api_005_derived_definitions_load() {
    let two = json!({"LITERAL":2});
    let copier = free_card(
        "test.copier",
        "Artifact",
        json!({"kind":"ACTIVATED","abilityId":"copy","cost":[{"cost":"TAP_SOURCE"}],
            "effect":[{"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"}}]}),
    );
    for (cards, steps) in [
        (makers(), 60),
        (
            vec![sorcery("test.amass", json!({"op":"AMASS","n":two}))],
            60,
        ),
        (
            vec![sorcery("test.ally", json!({"op":"EMPOWER_ALLY","n":two}))],
            60,
        ),
        (vec![copier], 25),
    ] {
        let (e, id) = token_match(&cards, steps);
        let log = e.export_replay_log(id).expect("export");
        let derived = unknown_ids(&log, &cards);
        assert!(!derived.is_empty(), "{}", cards[0].card_def_id);
        assert!(derived.iter().all(|id| is_derived_id(id)), "{derived:?}");
        assert!(derived.iter().all(|id| e.card_definition(id).is_none()));
        let decoded = ReplayLog::decode(&log.encode().expect("encodes")).expect("decodes");
        let mut fresh = RulesEngine::new();
        let r = load_replay_log(&mut fresh, &decoded, &cards, None).expect("loads");
        assert_eq!(
            r,
            ReplayLoadResult {
                drift: DriftReport::default(),
                session: Some(MatchSessionId(1)),
                applied_actions: log.actions.len(),
                state_hash: Some(log.final_state_hash().to_owned()),
                unconfirmed_definitions: Vec::new(),
            }
        );
        assert_eq!(fresh.export_replay_log(MatchSessionId(1)), Ok(log));
        assert!(derived.iter().all(|id| fresh.card_definition(id).is_none()));
    }
}

/// REQ-API-005: every prefix loads and lists exactly the derived ids it has not made yet.
#[test]
fn req_api_005_prefix_lists_unconfirmed_definitions() {
    let (cards, log) = token_log();
    let all = unknown_ids(&log, &cards);
    let mut counts = Vec::new();
    for n in 0..=log.actions.len() {
        let mut engine = RulesEngine::new();
        let r = load_replay_log(&mut engine, &log, &cards, Some(n)).expect("loads");
        assert!(r.drift.is_empty(), "{}", r.drift);
        let session = r.session.expect("session");
        let made = engine.export_replay_log(session).expect("export").header;
        let expected: Vec<_> = all
            .iter()
            .filter(|id| !made.definition_hashes.contains_key(*id))
            .cloned()
            .collect();
        assert_eq!(r.unconfirmed_definitions, expected, "after {n}");
        counts.push(expected.len());
    }
    counts.dedup();
    assert_eq!(counts, [2, 1, 0]);
}

/// REQ-API-005, R11: a derived id the match never made is `DefinitionMissing` on a full replay
/// and unconfirmed on a prefix; a wrong hash of one it made is `DefinitionChanged`, not
/// `Malformed`. Entries ascend by id.
#[test]
fn req_api_005_derived_definitions_are_confirmed() {
    let (cards, log) = token_log();
    let len = log.actions.len();
    let real = unknown_ids(&log, &cards);
    let low = derived_id(&"0".repeat(64));
    let high = derived_id(&"f".repeat(64));
    let wrong = "b".repeat(64);
    let mut l = log.clone();
    for id in [&low, &high] {
        l.header.definition_hashes.insert(id.clone(), wrong.clone());
    }
    let both = vec![missing(&low, &wrong), missing(&high, &wrong)];
    expect_drift(&l, &cards, both);
    let refused = load(&l, &cards, Some(len)).expect("loads");
    assert_eq!(refused.drift.entries.len(), 2);
    assert!(refused.unconfirmed_definitions.is_empty());
    let r = load(&l, &cards, Some(len - 1)).expect("loads");
    assert!(r.session.is_some() && r.drift.is_empty());
    assert_eq!(r.unconfirmed_definitions, [low.clone(), high.clone()]);
    // A wrong hash of a token that was made, between the two.
    let good = l
        .header
        .definition_hashes
        .insert(real[0].clone(), wrong.clone())
        .expect("pinned");
    let changed = differs(&real[0], &wrong, &good);
    expect_drift(
        &l,
        &cards,
        vec![
            missing(&low, &wrong),
            changed.clone(),
            missing(&high, &wrong),
        ],
    );
    let r = load(&l, &cards, Some(len - 1)).expect("loads");
    assert_eq!(r.drift.entries, [changed]);
    assert_eq!(
        (r.session, r.applied_actions, r.state_hash),
        (None, 0, None)
    );
    assert!(r.unconfirmed_definitions.is_empty());
    let r = load(&l, &cards, Some(0)).expect("loads");
    assert!(r.session.is_some());
    assert_eq!(r.unconfirmed_definitions.len(), 4);
    // A token the log does not pin is still refused.
    let mut l = log;
    l.header.definition_hashes.remove(&real[0]);
    assert!(matches!(
        load(&l, &cards, None),
        Err(ReplayError::Malformed(_))
    ));
}

/// REQ-API-005: a changed template is drift of the card that holds it. Drift found before
/// playback lists no derived id, and an error of the playback stays that error.
#[test]
fn req_api_005_changed_template_is_drift_of_its_card() {
    let (cards, mut log) = token_log();
    let bogus = derived_id(&"0".repeat(64));
    let pins = &mut log.header.definition_hashes;
    pins.insert(bogus, "b".repeat(64));
    let edited = [maker(ONE, 3), cards[1].clone()];
    let (old, new) = (&cards[0].definition_hash, &edited[0].definition_hash);
    assert_ne!(old, new);
    expect_drift(&log, &edited, vec![differs(ONE, old, new)]);
    let r = load(&log, &edited, Some(0)).expect("loads");
    assert_eq!(r.drift.entries, [differs(ONE, old, new)]);
    assert!(r.unconfirmed_definitions.is_empty());
    log.state_hashes[2] = format!("0x{}", "1".repeat(64));
    assert!(matches!(
        load(&log, &cards, None),
        Err(ReplayError::Diverged { applied: 2, .. })
    ));
}

/// REQ-API-005, R12: malformed ids, ids the database has and ids a deck names are ordinary ones.
/// They are compared before playback.
#[test]
fn req_api_005_only_derived_ids_are_deferred() {
    let (cards, log) = token_log();
    let hash = "b".repeat(64);
    for id in malformed_ids() {
        let mut l = log.clone();
        l.header.definition_hashes.insert(id.clone(), hash.clone());
        for up_to in [Some(0), None] {
            let r = load(&l, &cards, up_to).expect("loads");
            assert_eq!(r.drift.entries, [missing(&id, &hash)]);
        }
    }
    let id = derived_id(&"0".repeat(64));
    let mut pinned = log.clone();
    let pins = &mut pinned.header.definition_hashes;
    pins.insert(id.clone(), hash.clone());
    // In the database.
    let supplied = maker(&id, 5);
    let mut db = cards.clone();
    db.push(supplied.clone());
    let r = load(&pinned, &db, Some(0)).expect("loads");
    let loaded = &supplied.definition_hash;
    assert_eq!(r.drift.entries, [differs(&id, &hash, loaded)]);
    // Named by a deck.
    for place in 0..3 {
        let mut l = pinned.clone();
        let deck = &mut l.decks[1];
        let entry = DeckEntry {
            card_def_id: id.clone(),
            count: 1,
        };
        match place {
            0 => deck.main.push(entry),
            1 => deck.sideboard.push(entry),
            _ => deck.command_zone.push(id.clone()),
        }
        let r = load(&l, &cards, Some(0)).expect("loads");
        assert_eq!(r.drift.entries, [missing(&id, &hash)], "place {place}");
    }
}

/// REQ-API-005, REQ-API-003: the tokens of a timeline that was rewound are pinned and confirmed.
#[test]
fn req_api_005_rewound_tokens_load() {
    let cards = makers();
    let mut e = RulesEngine::new();
    e.register_card_definitions(cards.clone());
    let mut c = token_config(&cards);
    c.format.allow_engine_undo = true;
    let id = e.create_match(c, 7).expect("match");
    let mut ticks = 0;
    let pins = |e: &RulesEngine| unknown_ids(&e.export_replay_log(id).expect("export"), &cards);
    while pins(&e).is_empty() {
        play_all(&mut e, id, 1);
        ticks += 1;
        assert!(ticks < 60);
    }
    let rewind = SandboxRequest {
        command: SandboxCommand::RewindToSnapshot { ticks: 2 },
        run_sba_and_triggers_after: false,
    };
    e.execute_sandbox_command(id, &rewind).expect("rewinds");
    e.concede(id, P2).expect("concedes");
    let log = e.export_replay_log(id).expect("export");
    assert_eq!(unknown_ids(&log, &cards).len(), 1);
    let r = load(&log, &cards, None).expect("loads");
    assert!(r.drift.is_empty(), "{}", r.drift);
    assert_eq!(r.state_hash.as_deref(), Some(log.final_state_hash()));
}

/// REQ-API-002, REQ-CORE-004, REQ-API-004: a match with inline tokens survives a save, a plain
/// fork and a determinized fork; none of them needs the definitions of the tokens. Such a
/// session has no journal.
#[test]
fn req_api_002_inline_tokens_survive_save_and_fork() {
    let (mut e, id) = token_match(&makers(), 60);
    let state = |e: &RulesEngine, id| e.get_omniscient_state(id).expect("state").state_hash;
    let bytes = e.serialize_state(id).expect("saves");
    let mut fresh = RulesEngine::new();
    let restored = fresh.deserialize_state(&bytes).expect("restores");
    assert_eq!(state(&fresh, restored), state(&e, id));
    assert_eq!(fresh.serialize_state(restored).as_ref(), Ok(&bytes));
    let same = e.deserialize_state(&bytes).expect("restores");
    let plain = e.fork_match(id, ForkOptions::default()).expect("forks");
    for copy in [same, plain] {
        assert_eq!(state(&e, copy), state(&e, id));
        assert_eq!(e.export_replay_log(copy), Err(ReplayError::NotRecorded));
    }
    for viewer in [P1, P2] {
        let options = ForkOptions {
            determinize_for: Some(viewer),
            fork_salt: Some(3),
            unknown_card_prior: prior(),
        };
        let fork = e.fork_match(id, options).expect("forks");
        let bytes = e.serialize_state(fork).expect("saves");
        let copy = e.deserialize_state(&bytes).expect("restores");
        play_all(&mut e, fork, 5);
        play_all(&mut e, copy, 5);
        assert_eq!(state(&e, fork), state(&e, copy));
        assert_eq!(e.export_replay_log(fork), Err(ReplayError::NotRecorded));
    }
    for copy in [id, same, plain] {
        play_all(&mut e, copy, 5);
    }
    assert_eq!(state(&e, same), state(&e, id));
    assert_eq!(state(&e, plain), state(&e, id));
}

/// What each opponent may hold.
fn prior() -> crate::fork::UnknownCardPrior {
    let list = |id: &str| [(id.to_owned(), 5)].into();
    let mut prior = crate::fork::UnknownCardPrior::default();
    let seats: [(PlayerId, &str); 2] = [(P1, ONE), (P2, TWO)];
    prior.lists.extend(seats.map(|(p, id)| (p, list(id))));
    prior
}
