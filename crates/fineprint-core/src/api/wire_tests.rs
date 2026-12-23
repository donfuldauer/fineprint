// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of `serialize_state` / `deserialize_state` and the session envelope
//! (REQ-API-002, R12). Synthetic cards only (R5).

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_base::prng::Pcg64Dxsm;

use super::test_support::{GREEN, P1, P2, config, engine, play, started, variant};
use super::wire::{AnswerWire, SessionWire, TerminalWire};
use super::{
    ApiError, ForkOptions, IRulesEngine, MatchConfig, MatchSessionId, PriorityYieldConfig,
    RulesEngine, YieldPoint,
};
use crate::choice::{ChoiceResponse, ChoiceTarget, ChoiceValue};
use crate::format::{PolicyAction, TimeoutPolicy};
use crate::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use crate::zones::{Position, ZoneId};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior, SupportStatus};

/// Restores `id` of `e` into `e` and checks the round trip: same pending choice, byte-stable
/// re-serialization; then plays both sessions on and compares every result.
fn check_round_trip(e: &mut RulesEngine, id: MatchSessionId, then: usize) {
    let bytes = e.serialize_state(id).expect("bytes");
    let copy = e.deserialize_state(&bytes).expect("restores");
    assert_ne!(copy, id);
    assert_eq!(e.get_pending_choice(copy), e.get_pending_choice(id));
    assert_eq!(e.serialize_state(copy).expect("bytes"), bytes);
    // A fresh engine (no registered cards) restores it too: the payload is self-contained.
    let mut fresh = RulesEngine::new();
    let other = fresh.deserialize_state(&bytes).expect("restores");
    assert_eq!(fresh.serialize_state(other).expect("bytes"), bytes);
    let a = play(e, id, then);
    let b = play(e, copy, then);
    let c = play(&mut fresh, other, then);
    assert_eq!(a, b);
    assert_eq!(a, c);
    assert_eq!(e.serialize_state(id), e.serialize_state(copy));
}

/// REQ-API-002: round trips at the start, mid-mulligan, mid-turn and after the game.
#[test]
fn req_api_002_round_trip_at_several_points() {
    for (steps, then) in [(0, 5), (1, 5), (9, 12), (25, 40)] {
        let (mut e, id) = started(TimeoutPolicy::AutoPass, 31);
        play(&mut e, id, steps);
        check_round_trip(&mut e, id, then);
    }
    // After the game.
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 31);
    play(&mut e, id, 10_000);
    assert!(e.get_pending_choice(id).expect("s").is_none());
    check_round_trip(&mut e, id, 1);
    let bytes = e.serialize_state(id).expect("bytes");
    let copy = e.deserialize_state(&bytes).expect("restores");
    assert_eq!(e.game_over(copy), e.game_over(id));
}

/// REQ-API-002: a concession and a timeout loss survive the round trip; yields are not
/// serialized (bytes identical with and without them; a restored session has none).
#[test]
fn req_api_002_round_trip_terminal_and_unserialized_yields() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 37);
    play(&mut e, id, 4);
    let without_yields = e.serialize_state(id).expect("bytes");
    e.set_player_yields(
        id,
        P2,
        PriorityYieldConfig {
            auto_pass_until: Some(YieldPoint::OwnNextTurn),
        },
    )
    .expect("yields");
    let with_yields = e.serialize_state(id).expect("bytes");
    let copy = e.deserialize_state(&with_yields).expect("restores");
    assert_eq!(with_yields, without_yields);
    assert_eq!(e.player_yields(copy, P2), Ok(None));
    e.concede(id, P1).expect("concede");
    check_round_trip(&mut e, id, 1);
    let bytes = e.serialize_state(id).expect("bytes");
    let copy = e.deserialize_state(&bytes).expect("restores");
    assert_eq!(e.game_over(copy), e.game_over(id));
    assert_eq!(e.concede(copy, P2), Err(ApiError::GameOver));

    let (mut e, id) = started(TimeoutPolicy::GameLoss, 37);
    let chooser = e.get_pending_choice(id).expect("s").expect("p").chooser;
    e.submit_timeout(id, chooser).expect("loss");
    let bytes = e.serialize_state(id).expect("bytes");
    let copy = e.deserialize_state(&bytes).expect("restores");
    assert_eq!(e.game_over(copy), e.game_over(id));
}

/// REQ-API-002, R12: empty, truncated and random payloads are refused without a panic.
#[test]
fn req_api_002_corrupt_payloads_are_refused() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 41);
    play(&mut e, id, 6);
    let bytes = e.serialize_state(id).expect("bytes");
    assert!(matches!(
        e.deserialize_state(&[]),
        Err(ApiError::CorruptState(_))
    ));
    // Every truncation (in steps, to bound the run time) and one trailing byte.
    let step = (bytes.len() / 64).max(1);
    for len in (0..bytes.len()).step_by(step) {
        assert!(
            matches!(
                e.deserialize_state(&bytes[..len]),
                Err(ApiError::CorruptState(_))
            ),
            "prefix {len}"
        );
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(matches!(
        e.deserialize_state(&longer),
        Err(ApiError::CorruptState(_))
    ));
    // Bounded random bytes from a literal-seeded PRNG.
    let mut prng = Pcg64Dxsm::from_u64_seed(0x5eed_0079);
    for round in 0..300 {
        let len = usize::try_from(prng.next_u64() % 512).expect("small");
        let junk: Vec<u8> = (0..len).map(|_| prng.next_u64().to_le_bytes()[0]).collect();
        assert!(
            matches!(e.deserialize_state(&junk), Err(ApiError::CorruptState(_))),
            "round {round}"
        );
    }
    // Random single-byte corruptions of a real payload never panic; anything accepted is a
    // working session.
    for _ in 0..200 {
        let mut flipped = bytes.clone();
        let at = usize::try_from(prng.next_u64() % u64::try_from(bytes.len()).expect("len"))
            .expect("index");
        flipped[at] ^= prng.next_u64().to_le_bytes()[0] | 1;
        if let Ok(copy) = e.deserialize_state(&flipped) {
            e.get_pending_choice(copy).expect("a working session");
            e.serialize_state(copy).expect("a working session");
        }
    }
}

/// One edit of an envelope.
type Edit = Box<dyn FnOnce(&mut SessionWire)>;

/// Re-encodes `bytes` after `edit` changed the envelope.
fn edited(bytes: &[u8], edit: impl FnOnce(&mut SessionWire)) -> Vec<u8> {
    let mut wire = SessionWire::from_bytes(bytes).expect("decodes");
    edit(&mut wire);
    wire.to_bytes().expect("encodes")
}

/// REQ-API-002, R11, R12: well-formed but inconsistent envelopes are refused.
#[test]
fn req_api_002_inconsistent_envelopes_are_refused() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 43);
    play(&mut e, id, 3);
    let bytes = e.serialize_state(id).expect("bytes");
    let refused: Vec<Edit> = vec![
        Box::new(|w| w.magic = "other".to_owned()),
        Box::new(|w| w.format_version = 1),
        Box::new(|w| w.format_version = 3),
        Box::new(|w| w.rules_baseline = "other".to_owned()),
        Box::new(|w| w.seed ^= 1),
        Box::new(|w| w.state.push(0)),
        Box::new(|w| w.cards[0] = w.cards[0].replacen("\"name\":\"", "\"name\":\"x", 1)),
        Box::new(|w| w.cards[0] = w.cards[0].replace("AUTO_PARSED", "PARTIAL")),
        Box::new(|w| {
            let first = w.cards[0].clone();
            w.cards.push(first);
        }),
        Box::new(|w| w.cards.clear()),
        Box::new(|w| w.answers.push(AnswerWire::TakeMulligan)),
        Box::new(|w| w.answers.insert(0, AnswerWire::PassPriority)),
        Box::new(|w| w.answers.push(AnswerWire::KeepHand { bottom: vec![1] })),
        Box::new(|w| w.starting_player = Some(9)),
        Box::new(|w| w.decks.pop().map(|_| ()).unwrap_or(())),
        Box::new(|w| w.terminal = Some(TerminalWire::Concede(9))),
    ];
    for (i, edit) in refused.into_iter().enumerate() {
        let payload = edited(&bytes, edit);
        assert!(
            matches!(
                e.deserialize_state(&payload),
                Err(ApiError::CorruptState(_))
            ),
            "edit {i}"
        );
    }
    // The unchanged envelope still restores.
    assert!(e.deserialize_state(&bytes).is_ok());
    // A terminal entry after a game that already ended by a state-based action.
    play(&mut e, id, 10_000);
    let over = e.serialize_state(id).expect("bytes");
    let late = edited(&over, |w| w.terminal = Some(TerminalWire::Concede(1)));
    assert!(matches!(
        e.deserialize_state(&late),
        Err(ApiError::CorruptState(_))
    ));
}

/// REQ-API-002: every answer variant survives the wire mirror.
#[test]
fn req_api_002_answer_wire_mirror_round_trips() {
    let o = ObjectId::new(3);
    let t = ChoiceTarget::Player(PlayerId::new(2));
    let u = ChoiceTarget::Object(o);
    let all = vec![
        ChoiceResponse::PassPriority,
        ChoiceResponse::PlayLand {
            object: o,
            face_index: 1,
        },
        ChoiceResponse::InitiateCast {
            object: o,
            face_index: 0,
            cast_mode: "m".to_owned(),
        },
        ChoiceResponse::Activate {
            object: o,
            ability_id: "a".to_owned(),
        },
        ChoiceResponse::SpecialAction {
            kind: "k".to_owned(),
            object: o,
        },
        ChoiceResponse::SelectModes { modes: vec![0, 2] },
        ChoiceResponse::ConfigureCosts {
            alternative: Some(1),
            additional: vec![0],
            x: Some(3),
            symbol_options: vec![1],
            harmonize: Some(o),
        },
        ChoiceResponse::SelectTargets {
            targets: vec![vec![t, u]],
        },
        ChoiceResponse::SubmitDivision {
            assignments: vec![(t, 2), (u, 1)],
        },
        ChoiceResponse::PayCosts {
            auto_pay: false,
            methods: vec![(0, vec![o])],
            mana_abilities: vec![(o, "m".to_owned())],
        },
        ChoiceResponse::DeclineOptionalPayment,
        ChoiceResponse::CancelAndRollback,
        ChoiceResponse::SubmitAttackers {
            attacks: vec![(o, t)],
        },
        ChoiceResponse::SubmitBlockers {
            blocks: vec![(o, vec![ObjectId::new(4)])],
        },
        ChoiceResponse::OrderTriggers { order: vec![1, 0] },
        ChoiceResponse::Yes,
        ChoiceResponse::No,
        ChoiceResponse::SelectReplacement { index: 2 },
        ChoiceResponse::SubmitObjectSelection { objects: vec![o] },
        ChoiceResponse::SubmitOrdering {
            top: vec![o],
            bottom: vec![ObjectId::new(5)],
            graveyard: vec![ObjectId::new(6)],
        },
        ChoiceResponse::SubmitPlayer {
            player: PlayerId::new(1),
        },
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Number(-4),
        },
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text("v".to_owned()),
        },
        ChoiceResponse::SubmitCardName {
            name: "test.name".to_owned(),
        },
        ChoiceResponse::SubmitSet { objects: vec![o] },
        ChoiceResponse::Accept,
        ChoiceResponse::Shorten { at_index: 7 },
        ChoiceResponse::KeepHand { bottom: vec![o] },
        ChoiceResponse::TakeMulligan,
        ChoiceResponse::SubmitPregame { objects: vec![o] },
    ];
    for r in all {
        let wire = AnswerWire::from(&r);
        let encoded = rmp_serde::to_vec_named(&wire).expect("encodes");
        let decoded: AnswerWire = rmp_serde::from_slice(&encoded).expect("decodes");
        assert_eq!(ChoiceResponse::from(decoded), r);
    }
}

/// REQ-API-002, R12: a flipped bit at every byte offset is refused.
#[test]
fn req_api_002_every_flipped_byte_is_refused() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 47);
    play(&mut e, id, 5);
    let bytes = e.serialize_state(id).expect("bytes");
    for at in 0..bytes.len() {
        for mask in [0x01u8, 0x20, 0xFF] {
            let mut bad = bytes.clone();
            bad[at] ^= mask;
            assert!(
                matches!(e.deserialize_state(&bad), Err(ApiError::CorruptState(_))),
                "offset {at} mask {mask:#x}"
            );
        }
    }
}

/// REQ-API-002, R12: every proper prefix and one appended byte are refused.
#[test]
fn req_api_002_every_prefix_and_appended_byte_is_refused() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 47);
    play(&mut e, id, 5);
    let bytes = e.serialize_state(id).expect("bytes");
    for len in 0..bytes.len() {
        assert!(
            matches!(
                e.deserialize_state(&bytes[..len]),
                Err(ApiError::CorruptState(_))
            ),
            "prefix {len}"
        );
    }
    for extra in [0u8, 1, 0xFF] {
        let mut longer = bytes.clone();
        longer.push(extra);
        assert!(matches!(
            e.deserialize_state(&longer),
            Err(ApiError::CorruptState(_))
        ));
    }
}

/// REQ-API-002: serialize(deserialize(serialize(x))) == serialize(x).
#[test]
fn req_api_002_serialization_is_byte_stable() {
    let (mut e, id) = started(TimeoutPolicy::AutoPass, 47);
    play(&mut e, id, 8);
    let first = e.serialize_state(id).expect("bytes");
    let copy = e.deserialize_state(&first).expect("restores");
    assert_eq!(e.serialize_state(copy).expect("bytes"), first);
    let wire = SessionWire::from_bytes(&first).expect("decodes");
    assert_eq!(wire.to_bytes().expect("encodes"), first);
}

/// CR-029 retains both v1 member spellings and replay-only required nullable fields.
#[test]
fn req_api_005_legacy_answer_fields_are_strict() {
    use super::wire::ResponseWire;
    use serde_json::{from_value, json};
    let answer = ChoiceResponse::PlayLand {
        object: ObjectId::new(12),
        face_index: 1,
    };
    let session = json!({"playLand":{"object":12,"face_index":1}});
    let replay = json!({"playLand":{"object":12,"faceIndex":1}});
    assert_eq!(json!(AnswerWire::from(&answer)), session);
    assert_eq!(json!(ResponseWire::from(&answer)), replay);
    assert!(from_value::<ResponseWire>(session).is_err());
    assert!(from_value::<AnswerWire>(replay).is_err());
    assert!(
        from_value::<AnswerWire>(json!({"configureCosts":{"additional":[],"symbol_options":[]}}))
            .is_ok()
    );
    let mut value = json!({"configureCosts":{"additional":[],"symbolOptions":[],"alternative":null,"x":null,"harmonize":null}});
    assert!(from_value::<ResponseWire>(value.clone()).is_ok());
    value["configureCosts"]
        .as_object_mut()
        .expect("object")
        .remove("harmonize");
    assert!(from_value::<ResponseWire>(value).is_err());
}

const BUILDER: &str = "test.drone_builder";
const TOKEN: &str = "test.drone_token";
const VAULT: &str = "test.vault";
/// Sorts before every other synthetic id.
const VAULT_2: &str = "test.a_vault";

/// A card that creates [`TOKEN`], then that token.
fn builder_and_token() -> [CardDefinitionDSL; 2] {
    [
        include_bytes!("../../../../tests/fixtures/cards/demo/drone_builder.json").as_slice(),
        include_bytes!("../../../../tests/fixtures/cards/demo/drone_token.json").as_slice(),
    ]
    .map(|b| CardDefinitionDSL::from_json(b).expect("fixture loads"))
}

/// A dungeon: every match that opens with it issues each player a card of it.
fn dungeon(id: &str) -> CardDefinitionDSL {
    let mut d = variant(id, SupportStatus::AutoParsed);
    d.layout = LayoutBehavior::Dungeon;
    let face = &mut d.faces[0];
    face.name = id.to_owned();
    face.card_types = vec!["Dungeon".to_owned()];
    face.abilities = serde_json::from_value(serde_json::json!([
        {"kind":"KEYWORD","abilityId":"layout","keyword":"DUNGEON_LAYOUT","params":{"rooms":[
            {"id":"hall","exits":["vault"]},{"id":"vault","exits":[]}]}}
    ]))
    .expect("rooms");
    d.seal().expect("seals")
}

fn register(e: &mut RulesEngine, defs: impl IntoIterator<Item = CardDefinitionDSL>) {
    let report = e.register_card_definitions(defs.into_iter().collect());
    assert!(report.rejected.is_empty(), "{report:?}");
}

fn command(command: SandboxCommand) -> SandboxRequest {
    SandboxRequest {
        command,
        run_sba_and_triggers_after: false,
    }
}

fn spawn(card: &str, zone: ZoneId) -> SandboxRequest {
    command(SandboxCommand::SpawnCard {
        card_def_id: card.to_owned(),
        zone,
        position: Position::Bottom,
        owner: P1,
        controller: P1,
        face_down: false,
    })
}

fn run(e: &mut RulesEngine, id: MatchSessionId, request: &SandboxRequest) {
    e.execute_sandbox_command(id, request).expect("edit");
}

fn set_life(n: i64) -> SandboxRequest {
    command(SandboxCommand::MutatePlayer {
        player: P1,
        mutations: vec![PlayerMutation::SetLife(n)],
    })
}

/// The recorded late entries of a session.
fn late(e: &RulesEngine, id: MatchSessionId) -> Vec<(usize, Vec<String>)> {
    let bytes = e.serialize_state(id).expect("bytes");
    SessionWire::from_bytes(&bytes).expect("decodes").late_cards
}

fn entry(at: usize, ids: &[&str]) -> (usize, Vec<String>) {
    (at, ids.iter().map(|&i| i.to_owned()).collect())
}

fn has_field(bytes: &[u8]) -> bool {
    bytes.windows(9).any(|w| w == b"lateCards")
}

/// A config that also admits dungeons, whose definitions register as UNSUPPORTED.
fn open_config() -> MatchConfig {
    let mut c = config(TimeoutPolicy::AutoPass);
    c.format.card_policy.on_unsupported = PolicyAction::Warn;
    c
}

/// A started match, two decisions in, on an engine that learns `late` only then.
fn learned(late: impl IntoIterator<Item = CardDefinitionDSL>) -> (RulesEngine, MatchSessionId) {
    let mut e = engine();
    let id = e.create_match(open_config(), 53).expect("match");
    play(&mut e, id, 2);
    register(&mut e, late);
    (e, id)
}

/// Edits: 0 life, 1 late card with its token, 2 opening card, 3 late dungeon.
fn two_late_spawns() -> (RulesEngine, MatchSessionId) {
    let [builder, token] = builder_and_token();
    let (mut e, id) = learned([builder, token, dungeon(VAULT)]);
    run(&mut e, id, &set_life(17));
    run(&mut e, id, &spawn(BUILDER, ZoneId::Battlefield));
    run(&mut e, id, &spawn(GREEN, ZoneId::Battlefield));
    play(&mut e, id, 3);
    run(&mut e, id, &spawn(VAULT, ZoneId::Command));
    (e, id)
}

/// REQ-API-002: a save without late cards has no `lateCards` member and keeps its bytes.
#[test]
fn req_api_002_saves_without_late_cards_are_unchanged() {
    let (mut e, id) = learned([dungeon(VAULT)]);
    for request in [
        None,
        Some(set_life(9)),
        Some(spawn(GREEN, ZoneId::Hand(P1))),
    ] {
        if let Some(request) = request {
            run(&mut e, id, &request);
        }
        assert!(!has_field(&e.serialize_state(id).expect("bytes")));
        assert_eq!(late(&e, id), []);
        check_round_trip(&mut e, id, 2);
    }
    // A rejected late spawn records nothing.
    let nobody = command(SandboxCommand::SpawnCard {
        card_def_id: VAULT.to_owned(),
        zone: ZoneId::Command,
        position: Position::Bottom,
        owner: PlayerId::new(9),
        controller: PlayerId::new(9),
        face_down: false,
    });
    let before = e.serialize_state(id).expect("bytes");
    e.execute_sandbox_command(id, &nobody).expect_err("nobody");
    assert_eq!(e.serialize_state(id).expect("bytes"), before);
}

/// REQ-API-002, REQ-API-003, REQ-CORE-001: a dungeon first added by a sandbox spawn gets no
/// opening cards when its save is restored.
#[test]
fn req_api_002_late_dungeon_round_trips() {
    let (mut e, id) = learned([dungeon(VAULT)]);
    run(&mut e, id, &spawn(VAULT, ZoneId::Command));
    assert_eq!(late(&e, id), [entry(0, &[VAULT])]);
    let bytes = e.serialize_state(id).expect("bytes");
    assert!(has_field(&bytes));
    // The same save as an older engine wrote it was never restorable, and still is not.
    let legacy = edited(&bytes, |w| w.late_cards.clear());
    assert!(matches!(
        e.deserialize_state(&legacy),
        Err(ApiError::CorruptState(_))
    ));
    // A second spawn adds no definition, and so no entry.
    run(&mut e, id, &spawn(VAULT, ZoneId::Command));
    assert_eq!(late(&e, id), [entry(0, &[VAULT])]);
    check_round_trip(&mut e, id, 12);
}

/// REQ-API-002, REQ-API-003, REQ-CORE-001: each entry has the position of its edit and every id
/// that edit added, tokens included; a restored session goes on recording.
#[test]
fn req_api_002_two_late_spawns_round_trip() {
    let (mut e, id) = two_late_spawns();
    let expected = [entry(1, &[BUILDER, TOKEN]), entry(3, &[VAULT])];
    assert_eq!(late(&e, id), expected);
    check_round_trip(&mut e, id, 4);

    let bytes = e.serialize_state(id).expect("bytes");
    let copy = e.deserialize_state(&bytes).expect("restores");
    register(&mut e, [dungeon(VAULT_2)]);
    for session in [id, copy] {
        run(&mut e, session, &spawn(VAULT_2, ZoneId::Command));
        assert_eq!(late(&e, session)[..2], expected);
        assert_eq!(late(&e, session)[2..], [entry(4, &[VAULT_2])]);
    }
    assert_eq!(e.serialize_state(id), e.serialize_state(copy));
    check_round_trip(&mut e, copy, 6);
}

/// REQ-API-002: an old save with a late card that is no dungeon restores as before.
#[test]
fn req_api_002_old_save_with_a_late_card_restores() {
    let (mut e, id) = learned(builder_and_token());
    run(&mut e, id, &spawn(BUILDER, ZoneId::Battlefield));
    let bytes = e.serialize_state(id).expect("bytes");
    let legacy = edited(&bytes, |w| w.late_cards.clear());
    let copy = e.deserialize_state(&legacy).expect("restores");
    assert_eq!(e.serialize_state(copy).expect("bytes"), legacy);
    assert_eq!(e.get_pending_choice(copy), e.get_pending_choice(id));
}

/// REQ-API-002, REQ-API-003: an entry also lists the token of an opening card that was
/// registered only after the match began. A restore takes both definitions from the save.
#[test]
fn req_api_002_late_token_of_an_opening_card() {
    let [builder, token] = builder_and_token();
    let mut e = engine();
    register(&mut e, [builder]);
    let mut c = open_config();
    c.decks[0].main[0].card_def_id = BUILDER.to_owned();
    let id = e.create_match(c, 53).expect("match");
    register(&mut e, [token, dungeon(VAULT)]);
    run(&mut e, id, &spawn(VAULT, ZoneId::Command));
    assert_eq!(late(&e, id), [entry(0, &[TOKEN, VAULT])]);
    check_round_trip(&mut e, id, 5);

    // An engine whose definitions of the same ids differ.
    let mut other = RulesEngine::new();
    register(
        &mut other,
        [TOKEN, VAULT].map(|id| variant(id, SupportStatus::AutoParsed)),
    );
    let bytes = e.serialize_state(id).expect("bytes");
    let copy = other.deserialize_state(&bytes).expect("restores");
    assert_eq!(other.serialize_state(copy).expect("bytes"), bytes);
}

/// REQ-API-002, REQ-API-003: a rewind past the spawn keeps the entry and the save restores.
#[test]
fn req_api_002_late_card_survives_a_rewind() {
    let mut e = engine();
    let mut c = open_config();
    c.format.allow_engine_undo = true;
    let id = e.create_match(c, 53).expect("match");
    play(&mut e, id, 3);
    register(&mut e, [dungeon(VAULT)]);
    let command_zone = |e: &RulesEngine, id| {
        let state = e.get_omniscient_state(id).expect("state");
        state.zones.command.len()
    };
    run(&mut e, id, &spawn(VAULT, ZoneId::Command));
    assert_eq!(command_zone(&e, id), 1);
    play(&mut e, id, 2);
    run(
        &mut e,
        id,
        &command(SandboxCommand::RewindToSnapshot { ticks: 3 }),
    );
    assert_eq!(command_zone(&e, id), 0, "rewound past the spawn");
    assert_eq!(late(&e, id), [entry(0, &[VAULT])]);
    check_round_trip(&mut e, id, 0);
    run(&mut e, id, &spawn(VAULT, ZoneId::Command));
    assert_eq!(late(&e, id), [entry(0, &[VAULT])]);
    check_round_trip(&mut e, id, 6);
}

/// REQ-API-002, REQ-API-003: a late spawn round-trips in both kinds of forks, before and after
/// the branch.
#[test]
fn req_api_002_late_cards_round_trip_in_forks() {
    let (mut e, id) = two_late_spawns();
    register(&mut e, [dungeon(VAULT_2)]);
    for (determinize_for, before) in [(None, 2), (Some(P1), 0)] {
        let options = ForkOptions {
            determinize_for,
            unknown_card_prior: crate::fork::UnknownCardPrior {
                lists: [(P2, [(super::test_support::RED.to_owned(), 5)].into())].into(),
            },
            ..ForkOptions::default()
        };
        let child = e.fork_match(id, options).expect("fork");
        assert_eq!(late(&e, child).len(), before);
        run(&mut e, child, &spawn(VAULT_2, ZoneId::Command));
        assert_eq!(late(&e, child).len(), before + 1);
        let bytes = e.serialize_state(child).expect("bytes");
        let copy = e.deserialize_state(&bytes).expect("restores");
        assert_eq!(e.serialize_state(copy).expect("bytes"), bytes);
        assert_eq!(play(&mut e, copy, 4), play(&mut e, child, 4));
    }
}

/// REQ-API-002, R12: every malformed `lateCards` list is refused.
#[test]
fn req_api_002_tampered_late_cards_are_refused() {
    let (mut e, id) = two_late_spawns();
    let bytes = e.serialize_state(id).expect("bytes");
    let good = edited(&bytes, |_| {});
    assert_eq!(good, bytes);
    assert!(e.deserialize_state(&good).is_ok());
    let first = || entry(1, &[BUILDER, TOKEN]);
    let last = || entry(3, &[VAULT]);
    let (order, unknown) = ("not in edit order", "of an unknown edit");
    let (kind, without) = ("spawns no card", "without the spawned card");
    let (ids, saved) = ("not ascending", "not saved or is listed twice");
    let refused = [
        (order, vec![last(), first()]),
        (order, vec![first(), first(), last()]),
        (
            order,
            vec![entry(1, &[BUILDER]), entry(1, &[TOKEN]), last()],
        ),
        (unknown, vec![first(), last(), entry(4, &[GREEN])]),
        (unknown, vec![first(), entry(4, &[VAULT])]),
        (unknown, vec![first(), entry(usize::MAX, &[VAULT])]),
        // An empty list.
        (without, vec![entry(1, &[]), last()]),
        (without, vec![first(), entry(2, &[]), last()]),
        (ids, vec![entry(1, &[TOKEN, BUILDER]), last()]),
        (ids, vec![entry(1, &[BUILDER, BUILDER, TOKEN]), last()]),
        (
            saved,
            vec![entry(1, &[BUILDER, TOKEN, "test.unsaved"]), last()],
        ),
        (saved, vec![first(), entry(3, &[TOKEN, VAULT])]),
        (kind, vec![entry(0, &[GREEN]), first(), last()]),
        (kind, vec![entry(0, &[BUILDER, TOKEN]), last()]),
        (without, vec![entry(1, &[TOKEN]), last()]),
        (without, vec![first(), entry(2, &[VAULT])]),
        // The configuration check runs without the late cards, so a deck card cannot be one.
        (GREEN, vec![first(), entry(2, &[GREEN]), last()]),
    ];
    for (i, (reason, list)) in refused.into_iter().enumerate() {
        let payload = edited(&bytes, |w| w.late_cards = list);
        match e.deserialize_state(&payload) {
            Err(ApiError::CorruptState(why)) => assert!(why.contains(reason), "{i}: {why}"),
            other => panic!("{i}: {other:?}"),
        }
    }
    // An indexed edit that is no sandbox request at all.
    for json in ["", "{", "null", "[[[["] {
        let payload = edited(&bytes, |w| w.edits[3].1 = json.to_owned());
        assert!(matches!(
            e.deserialize_state(&payload),
            Err(ApiError::CorruptState(_))
        ));
    }
    // The spawned card's definition is missing from the save.
    let payload = edited(&bytes, |w| w.cards.retain(|c| !c.contains(VAULT)));
    assert!(matches!(
        e.deserialize_state(&payload),
        Err(ApiError::CorruptState(_))
    ));
}

/// REQ-API-002: the wire form is an array of `[editIndex, [cardDefId, ...]]` pairs (CR-088).
#[test]
fn req_api_002_late_cards_wire_shape() {
    let (e, id) = two_late_spawns();
    let bytes = e.serialize_state(id).expect("bytes");
    let wire = SessionWire::from_bytes(&bytes).expect("decodes");
    assert_eq!(
        serde_json::to_value(&wire).expect("json")["lateCards"],
        serde_json::json!([[1, [BUILDER, TOKEN]], [3, [VAULT]]])
    );
    // Fixed arrays and integers, straight after the member name.
    let mut member = b"\xa9lateCards\x92\x92\x01\x92".to_vec();
    member.push(0xa0 | u8::try_from(BUILDER.len()).expect("short"));
    member.extend_from_slice(BUILDER.as_bytes());
    assert!(bytes.windows(member.len()).any(|w| w == member));
}
