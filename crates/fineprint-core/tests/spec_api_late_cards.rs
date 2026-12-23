// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Saves made after a sandbox command spawned a definition registered during the match
//! (REQ-API-002, REQ-API-003, REQ-CORE-001; SRS 13.2, 13.3). Black-box, from the work-item
//! brief for issue #379 only. All cards are synthetic (R5).
#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, ForkOptions, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceType, PendingChoiceRequest};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_core::format::{PolicyAction, preset};
use fineprint_core::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::card::{CardDefinitionDSL, ColorBitmask, LayoutBehavior, SupportStatus};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use support::*;

const P1: PlayerId = PlayerId::new(1);
const P2: PlayerId = PlayerId::new(2);

const SPELL: &str = "test.venture";
const DUNGEON_A: &str = "test.dungeon_a";
const DUNGEON_B: &str = "test.dungeon_b";
const MAKER: &str = "test.late_maker";
const TOKEN: &str = "test.late_token";

// ---------------------------------------------------------------------------------------------
// Synthetic cards.

fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    if ty != "Creature" {
        f.subtypes = vec![];
        f.power = None;
        f.toughness = None;
    }
    f.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}

fn dungeon(id: &str) -> CardDefinitionDSL {
    let mut d = def(include_str!(
        "../../../tests/fixtures/cards/sba/sba_dungeon.json"
    ));
    d.card_def_id = id.into();
    d.faces[0].name = id.into();
    d.layout = LayoutBehavior::Dungeon;
    d.support_status = SupportStatus::AutoParsed;
    d.known_gaps = None;
    d.faces[0].abilities = vec![
        serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"layout",
            "keyword":"DUNGEON_LAYOUT","params":{"rooms":[
                {"id":"entrance","exits":["bottom"]},{"id":"bottom","exits":[]}]}}))
        .unwrap(),
    ];
    d.seal().unwrap()
}

/// A creature that names a token definition.
fn maker() -> CardDefinitionDSL {
    let mut d = card(MAKER, "Creature", json!([]));
    d.related_tokens = Some(vec![TOKEN.into()]);
    d.seal().unwrap()
}

fn token() -> CardDefinitionDSL {
    let mut d = card(TOKEN, "Creature", json!([]));
    d.layout = LayoutBehavior::Token;
    d.seal().unwrap()
}

fn spell() -> CardDefinitionDSL {
    card(
        SPELL,
        "Instant",
        json!([{"kind":"SPELL","abilityId":"v","effect":[{"op":"VENTURE"}]}]),
    )
}

fn initial_cards() -> Vec<CardDefinitionDSL> {
    vec![
        spell(),
        dungeon("test.dungeon_m"),
        dungeon("test.dungeon_n"),
    ]
}

// ---------------------------------------------------------------------------------------------
// Match setup and driving.

fn register(e: &mut RulesEngine, cards: Vec<CardDefinitionDSL>) {
    let r = e.register_card_definitions(cards);
    assert!(r.rejected.is_empty(), "{r:?}");
}

/// Two players with six free venture instants each; 12 scripted steps, casting one of them
/// first when `venture`.
fn setup(venture: bool) -> (RulesEngine, MatchSessionId) {
    let mut e = RulesEngine::new();
    register(&mut e, initial_cards());
    let mut c = cfg();
    c.format.card_policy.on_unsupported = PolicyAction::Warn;
    c.format.deck.max_copies = 10;
    c.format.allow_engine_undo = true;
    c.starting_player = Some(P1);
    c.decks = vec![deck(&[(SPELL, 6)]); 2];
    let id = start(&mut e, c, 7);
    let mut cast = !venture;
    for _ in 0..12 {
        let q = pending(&e, id).unwrap();
        let mut a = scripted_answer(&q);
        if !cast
            && let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && let Some(x) = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
        {
            a = x.clone();
            cast = true;
        }
        respond(&mut e, id, q.chooser, q.request_id, a).unwrap();
    }
    assert!(cast, "a venture spell was cast");
    (e, id)
}

fn sandbox(
    e: &mut RulesEngine,
    id: MatchSessionId,
    command: SandboxCommand,
) -> Result<(), ApiError> {
    e.execute_sandbox_command(
        id,
        &SandboxRequest {
            command,
            run_sba_and_triggers_after: false,
        },
    )
    .map(|_| ())
}

fn spawn_command(card: &str, zone: ZoneId, owner: PlayerId) -> SandboxCommand {
    SandboxCommand::SpawnCard {
        card_def_id: card.into(),
        zone,
        position: Position::Top,
        owner,
        controller: owner,
        face_down: false,
    }
}

fn spawn(e: &mut RulesEngine, id: MatchSessionId, card: &str, zone: ZoneId) {
    sandbox(e, id, spawn_command(card, zone, P1)).expect("spawn accepted");
}

fn set_life(e: &mut RulesEngine, id: MatchSessionId, life: i64) {
    sandbox(
        e,
        id,
        SandboxCommand::MutatePlayer {
            player: P1,
            mutations: vec![PlayerMutation::SetLife(life)],
        },
    )
    .expect("set life accepted");
}

/// REQ-CORE-001: the two sessions show the same pending choice and checkpoint.
fn assert_same(a: &RulesEngine, left: MatchSessionId, b: &RulesEngine, right: MatchSessionId) {
    assert_eq!(pending(a, left), pending(b, right));
    assert_eq!(
        a.replay_checkpoint(left).unwrap(),
        b.replay_checkpoint(right).unwrap()
    );
}

/// Restores the save of `id` into the same engine and checks it matches the live match and
/// serializes to identical bytes.
fn restored(e: &mut RulesEngine, id: MatchSessionId) -> MatchSessionId {
    let saved = bytes(e, id);
    let copy = e.deserialize_state(&saved).expect("restores");
    assert_same(e, copy, e, id);
    assert_eq!(
        bytes(e, copy),
        saved,
        "restore + serialize is byte-identical"
    );
    copy
}

/// REQ-CORE-001: the same scripted actions give the same results in both sessions.
fn play_on(e: &mut RulesEngine, a: MatchSessionId, b: MatchSessionId) {
    for _ in 0..30 {
        if pending(e, a).is_none() {
            break;
        }
        let x = step(e, a);
        let y = step(e, b);
        assert_eq!(fp(&x), fp(&y));
    }
    assert_same(e, a, e, b);
    assert_eq!(bytes(e, a), bytes(e, b));
}

// ---------------------------------------------------------------------------------------------
// Save format helpers.

fn body(saved: &[u8]) -> Value {
    rmp_serde::from_slice(&saved[..saved.len() - 32]).expect("MessagePack body")
}

fn encode(body: &Value) -> Vec<u8> {
    let mut out = rmp_serde::to_vec_named(body).unwrap();
    let hash = fineprint_base::hash::sha256(&out);
    out.extend_from_slice(hash.as_bytes());
    out
}

fn late_cards(e: &RulesEngine, id: MatchSessionId) -> Value {
    body(&bytes(e, id))
        .get("lateCards")
        .cloned()
        .unwrap_or(Value::Null)
}

fn card_ids(saved: &Value) -> Vec<String> {
    saved["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let v: Value = serde_json::from_str(c.as_str().unwrap()).unwrap();
            v["cardDefId"].as_str().unwrap().to_owned()
        })
        .collect()
}

fn assert_refused(saved: &Value, what: &str) {
    let r = RulesEngine::new().deserialize_state(&encode(saved));
    assert!(
        matches!(r, Err(ApiError::CorruptState(_))),
        "{what}: expected CorruptState, got {r:?}"
    );
}

/// The unedited decode/re-encode restores, so that refusals are meaningful.
fn assert_reencodes(e: &RulesEngine, id: MatchSessionId) -> Value {
    let saved = body(&bytes(e, id));
    RulesEngine::new()
        .deserialize_state(&encode(&saved))
        .expect("the unedited re-encoding restores");
    saved
}

// ---------------------------------------------------------------------------------------------
// 1. The reported reproduction.

fn reproduce(late: CardDefinitionDSL, zone: ZoneId, venture: bool) {
    let (mut e, id) = setup(venture);
    e.deserialize_state(&bytes(&e, id))
        .expect("restores before the spawn");
    let name = late.card_def_id.clone();
    let late_copy = late.clone();
    let before = pending(&e, id);
    register(&mut e, vec![late]);
    assert_eq!(before, pending(&e, id));
    spawn(&mut e, id, &name, zone);
    let expected = pending(&e, id);
    let log = e.export_replay_log(id).unwrap();
    let db: Vec<_> = initial_cards().into_iter().chain([late_copy]).collect();
    RulesEngine::new()
        .load_replay_log(&log, &db, None)
        .expect("replay log loads");
    let copy = e
        .deserialize_state(&bytes(&e, id))
        .expect("restores after the spawn");
    assert_eq!(pending(&e, copy), expected);
    assert_eq!(
        e.replay_checkpoint(copy).unwrap(),
        e.replay_checkpoint(id).unwrap()
    );
}

/// REQ-API-002, REQ-API-003: control, a plain late card.
#[test]
fn req_api_002_003_reproduction_plain_late_card() {
    reproduce(def(GREEN_4_4), ZoneId::Battlefield, true);
}

/// REQ-API-002, REQ-API-003: a late dungeon after venturing.
#[test]
fn req_api_002_003_reproduction_late_dungeon_after_venture() {
    reproduce(dungeon(DUNGEON_A), ZoneId::Command, true);
}

/// REQ-API-002, REQ-API-003: a late dungeon without venturing.
#[test]
fn req_api_002_003_reproduction_late_dungeon_without_venture() {
    reproduce(dungeon(DUNGEON_A), ZoneId::Command, false);
}

// ---------------------------------------------------------------------------------------------
// 2. Two late spawns.

/// Edits: SetLife, spawn the maker (two ids), SetLife, spawn a late dungeon.
fn two_late_spawns() -> (RulesEngine, MatchSessionId) {
    let (mut e, id) = setup(true);
    register(&mut e, vec![maker(), token(), dungeon(DUNGEON_A)]);
    set_life(&mut e, id, 17);
    spawn(&mut e, id, MAKER, ZoneId::Battlefield);
    set_life(&mut e, id, 15);
    spawn(&mut e, id, DUNGEON_A, ZoneId::Command);
    (e, id)
}

/// REQ-API-002, REQ-CORE-001: two entries with the expected indexes and ascending ids; the
/// restore matches, re-serializes identically and plays on the same.
#[test]
fn req_api_002_two_late_spawns_with_a_token_and_a_dungeon() {
    let (mut e, id) = two_late_spawns();
    assert_eq!(
        late_cards(&e, id),
        json!([[1, [MAKER, TOKEN]], [3, [DUNGEON_A]]])
    );
    let saved = body(&bytes(&e, id));
    assert_eq!(saved["formatVersion"], 2);
    let ids = card_ids(&saved);
    for wanted in [MAKER, TOKEN, DUNGEON_A, SPELL] {
        assert!(ids.iter().any(|i| i == wanted), "{wanted} in {ids:?}");
    }
    assert!(ids.is_sorted(), "cards ascending: {ids:?}");
    let copy = restored(&mut e, id);
    play_on(&mut e, id, copy);
}

// ---------------------------------------------------------------------------------------------
// 3. Rewind.

fn has_object(e: &RulesEngine, id: MatchSessionId, card: &str) -> bool {
    let v = e.get_omniscient_state(id).unwrap();
    json!(v.zones).to_string().contains(&format!("\"{card}\""))
}

/// REQ-API-003, REQ-API-002: a rewind to before a late spawn keeps the definition; the save
/// restores, spawning again adds no second entry, and both play on the same.
#[test]
fn req_api_003_rewind_then_restore() {
    for (late, zone) in [
        (dungeon(DUNGEON_A), ZoneId::Command),
        (def(GREEN_4_4), ZoneId::Battlefield),
    ] {
        let name = late.card_def_id.clone();
        let (mut e, id) = setup(true);
        register(&mut e, vec![late]);
        // An earlier edit so that there is a recorded point before the spawn.
        set_life(&mut e, id, 18);
        spawn(&mut e, id, &name, zone);
        assert!(has_object(&e, id, &name));
        sandbox(&mut e, id, SandboxCommand::RewindToSnapshot { ticks: 0 }).unwrap();
        if has_object(&e, id, &name) {
            sandbox(&mut e, id, SandboxCommand::RewindToSnapshot { ticks: 1 }).unwrap();
        }
        assert!(!has_object(&e, id, &name), "rewound to before the spawn");
        let saved = body(&bytes(&e, id));
        assert!(
            card_ids(&saved).contains(&name),
            "definition stays in cards"
        );
        assert_eq!(saved["lateCards"], json!([[1, [name]]]));
        let copy = restored(&mut e, id);
        spawn(&mut e, id, &name, zone);
        spawn(&mut e, copy, &name, zone);
        assert_eq!(late_cards(&e, id), json!([[1, [name]]]), "no second entry");
        assert_eq!(late_cards(&e, copy), json!([[1, [name]]]));
        assert_same(&e, id, &e, copy);
        restored(&mut e, id);
        play_on(&mut e, id, copy);
    }
}

// ---------------------------------------------------------------------------------------------
// 4. A rejected spawn.

/// REQ-API-002: a refused spawn of a late card leaves no entry and the save restores.
#[test]
fn req_api_002_rejected_spawn_leaves_no_entry() {
    for late in [dungeon(DUNGEON_A), maker()] {
        let name = late.card_def_id.clone();
        let (mut e, id) = setup(true);
        register(&mut e, vec![late, token()]);
        let checkpoint = e.replay_checkpoint(id).unwrap();
        let r = sandbox(
            &mut e,
            id,
            spawn_command(&name, ZoneId::Command, PlayerId::new(9)),
        );
        assert!(r.is_err(), "spawn for a stranger is refused");
        assert_eq!(e.replay_checkpoint(id).unwrap(), checkpoint);
        let saved = body(&bytes(&e, id));
        assert!(saved.get("lateCards").is_none(), "{saved}");
        assert!(!card_ids(&saved).contains(&name));
        let copy = restored(&mut e, id);
        play_on(&mut e, id, copy);
    }
}

// ---------------------------------------------------------------------------------------------
// 5. Independence from the engine's registration.

/// REQ-API-002, REQ-CORE-001: a fresh engine with nothing registered restores; so does the
/// original engine after it registered more definitions, including new content under the id
/// of a late card.
#[test]
fn req_api_002_restore_takes_late_definitions_from_the_save() {
    let (mut e, id) = two_late_spawns();
    let saved = bytes(&e, id);

    let mut fresh = RulesEngine::new();
    let copy = fresh
        .deserialize_state(&saved)
        .expect("fresh engine restores");
    assert_same(&fresh, copy, &e, id);
    assert_eq!(bytes(&fresh, copy), saved);

    let mut changed = card(MAKER, "Creature", json!([]));
    changed.faces[0].subtypes = vec![];
    let changed = changed.seal().unwrap();
    let _ = e.register_card_definitions(vec![changed, dungeon(DUNGEON_B), def(RED_3_1)]);
    let copy = e
        .deserialize_state(&saved)
        .expect("restores after more registrations");
    let other = fresh.deserialize_state(&saved).expect("restores");
    assert_same(&e, copy, &fresh, other);
    assert_eq!(bytes(&e, copy), saved);
}

// ---------------------------------------------------------------------------------------------
// 6. Saves without late cards.

/// REQ-API-002: no sandbox, and a spawn of a card already in the match: no `lateCards` key and
/// identical bytes after restore.
#[test]
fn req_api_002_saves_without_late_cards_have_no_key() {
    let (mut e, id) = setup(true);
    let saved = body(&bytes(&e, id));
    assert!(saved.get("lateCards").is_none());
    assert!(saved.get("edits").is_none());
    assert_eq!(saved["formatVersion"], 2);
    restored(&mut e, id);

    spawn(&mut e, id, SPELL, ZoneId::Battlefield);
    let saved = body(&bytes(&e, id));
    assert!(saved.get("lateCards").is_none(), "{saved}");
    assert_eq!(saved["edits"].as_array().unwrap().len(), 1);
    let copy = restored(&mut e, id);
    play_on(&mut e, id, copy);
}

// ---------------------------------------------------------------------------------------------
// 7. Forks.

/// REQ-API-002: a fork of a match with a late spawn restores and serializes.
#[test]
fn req_api_002_fork_of_a_late_spawn_match_restores() {
    let (mut e, id) = two_late_spawns();
    let child = e.fork_match(id, ForkOptions::default()).expect("fork");
    let copy = restored(&mut e, child);
    play_on(&mut e, child, copy);
}

/// REQ-API-002: a determinized fork followed by a late spawn in the child saves and restores.
#[test]
fn req_api_002_late_spawn_in_a_determinized_fork() {
    let (mut e, id) = setup(true);
    let list = BTreeMap::from([(SPELL.to_owned(), 6)]);
    let child = e
        .fork_match(
            id,
            ForkOptions {
                determinize_for: Some(P1),
                fork_salt: Some(5),
                unknown_card_prior: UnknownCardPrior {
                    lists: BTreeMap::from([(P2, list)]),
                },
            },
        )
        .expect("determinized fork");
    register(&mut e, vec![dungeon(DUNGEON_A), maker(), token()]);
    spawn(&mut e, child, DUNGEON_A, ZoneId::Command);
    spawn(&mut e, child, MAKER, ZoneId::Battlefield);
    assert_eq!(
        late_cards(&e, child),
        json!([[0, [DUNGEON_A]], [1, [MAKER, TOKEN]]])
    );
    // A determinized fork's save is restored by the engine that made it.
    let copy = restored(&mut e, child);
    play_on(&mut e, child, copy);
}

// ---------------------------------------------------------------------------------------------
// 8. Agenda names.

const HIDDEN: &str = "test.agenda_hidden";
const DISCARD: &str = "test.discard_instant";
const LATE_NAME: &str = "a.late_name";

fn agenda() -> CardDefinitionDSL {
    let mut d = def(GREEN_2_2);
    d.card_def_id = HIDDEN.into();
    d.layout = LayoutBehavior::Intrigue;
    d.color_identity = ColorBitmask::NONE;
    let f = &mut d.faces[0];
    f.name = HIDDEN.into();
    f.card_types = vec!["Intrigue".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.mana_cost = None;
    f.abilities = vec![
        serde_json::from_value(
            json!({"kind":"KEYWORD","abilityId":"agenda","keyword":"HIDDEN_AGENDA"}),
        )
        .unwrap(),
    ];
    d.seal().unwrap()
}

/// Three players, each with one hidden agenda; names are chosen first (CR 702.106a).
fn intrigue() -> (RulesEngine, MatchSessionId) {
    let mut e = RulesEngine::new();
    let mut all = library();
    all.extend([agenda(), card(DISCARD, "Instant", json!([]))]);
    register(&mut e, all);
    let mut c = cfg();
    c.format = preset("intrigue").unwrap();
    c.format.deck.min_main = 15;
    c.format.deck_lists_open = true;
    c.format.allow_engine_undo = true;
    c.decks = (0..3)
        .map(|_| {
            let mut d = deck(&[(ID_GREEN_2_2, 8), (DISCARD, 7)]);
            d.sideboard = deck(&[(HIDDEN, 1)]).main;
            d
        })
        .collect();
    c.starting_player = Some(P1);
    let s = start(&mut e, c, 3);
    (e, s)
}

fn run_to_priority(e: &mut RulesEngine, s: MatchSessionId) {
    for _ in 0..60 {
        if pending(e, s).unwrap().choice_type == ChoiceType::PriorityAction {
            return;
        }
        step(e, s);
    }
    panic!("no priority");
}

/// All names chosen, a late card spawned, then rewound `ticks` decision ticks.
fn late_name_rewound(ticks: usize) -> (RulesEngine, MatchSessionId) {
    let (mut e, s) = intrigue();
    run_to_priority(&mut e, s);
    register(&mut e, vec![card(LATE_NAME, "Creature", json!([]))]);
    spawn(&mut e, s, LATE_NAME, ZoneId::Battlefield);
    sandbox(&mut e, s, SandboxCommand::RewindToSnapshot { ticks }).expect("rewind");
    (e, s)
}

fn answer_name(
    e: &mut RulesEngine,
    s: MatchSessionId,
    q: &PendingChoiceRequest,
    name: &str,
) -> bool {
    let a = ChoiceResponse::SubmitCardName { name: name.into() };
    respond(e, s, q.chooser, q.request_id, a).is_ok()
}

/// REQ-API-002, REQ-API-003: the engine refuses a spawn while a name is being chosen (any
/// card, late or not); the refusal leaves no entry and the save restores. A spawn once all
/// names are chosen saves and restores.
#[test]
fn req_api_002_003_spawn_at_a_naming_prompt_is_refused() {
    let (mut e, s) = intrigue();
    let q = pending(&e, s).unwrap();
    assert_eq!(q.choice_type, ChoiceType::ChooseCardName);
    register(&mut e, vec![card(LATE_NAME, "Creature", json!([]))]);
    for name in [LATE_NAME, ID_GREEN_2_2] {
        let r = sandbox(&mut e, s, spawn_command(name, ZoneId::Battlefield, P1));
        assert!(matches!(r, Err(ApiError::IllegalResponse(_))), "{r:?}");
    }
    assert_eq!(pending(&e, s), Some(q));
    assert_eq!(late_cards(&e, s), Value::Null);
    let copy = restored(&mut e, s);
    run_to_priority(&mut e, s);
    run_to_priority(&mut e, copy);
    assert_same(&e, s, &e, copy);

    spawn(&mut e, s, LATE_NAME, ZoneId::Battlefield);
    assert_eq!(late_cards(&e, s), json!([[0, [LATE_NAME]]]));
    let copy = restored(&mut e, s);
    play_on(&mut e, s, copy);
}

/// REQ-API-002, REQ-API-003: a rewind to a naming prompt after a late spawn; after a restore
/// the pending request, its default on timeout and the accepted names equal the live match's.
#[test]
fn req_api_002_003_agenda_names_survive_a_restore() {
    let ticks = (1..20)
        .find(|&t| {
            let (e, s) = late_name_rewound(t);
            pending(&e, s).unwrap().choice_type == ChoiceType::ChooseCardName
        })
        .expect("a rewind reaches a naming prompt");
    let (mut e, s) = late_name_rewound(ticks);
    let q = pending(&e, s).unwrap();
    let saved = bytes(&e, s);
    assert_eq!(late_cards(&e, s), json!([[0, [LATE_NAME]]]));
    let copy = e.deserialize_state(&saved).expect("restores");
    assert_eq!(pending(&e, copy), Some(q.clone()), "includes the default");
    assert_eq!(bytes(&e, copy), saved);
    for name in [
        LATE_NAME,
        HIDDEN,
        DISCARD,
        ID_GREEN_2_2,
        ID_RED_3_1,
        ID_BLUE_1_3,
        ID_UNREGISTERED,
    ] {
        let (mut live, l) = late_name_rewound(ticks);
        let mut fresh = RulesEngine::new();
        let r = fresh.deserialize_state(&saved).expect("restores");
        assert_same(&live, l, &fresh, r);
        let a = answer_name(&mut live, l, &q, name);
        let b = answer_name(&mut fresh, r, &q, name);
        assert_eq!(a, b, "acceptance of {name} differs after a restore");
        assert_same(&live, l, &fresh, r);
    }
    // The default itself, then play on.
    let copy = restored(&mut e, s);
    play_on(&mut e, s, copy);
}

// ---------------------------------------------------------------------------------------------
// 9. Tampering.

/// REQ-API-002: each broken `lateCards` condition alone is refused as corrupt state.
#[test]
fn req_api_002_tampered_late_cards_are_refused() {
    let (e, id) = two_late_spawns();
    let base = assert_reencodes(&e, id);
    assert_eq!(
        base["lateCards"],
        json!([[1, [MAKER, TOKEN]], [3, [DUNGEON_A]]])
    );
    assert_eq!(base["edits"].as_array().unwrap().len(), 4);
    let two = json!([MAKER, TOKEN]);
    let one = json!([DUNGEON_A]);
    let cases = [
        ("indexes swapped", json!([[3, two], [1, one]])),
        ("index repeated", json!([[1, two], [1, one]])),
        ("index equals edit count", json!([[1, two], [4, one]])),
        ("very large index", json!([[1, two], [u64::MAX, one]])),
        ("empty id list", json!([[1, two], [3, []]])),
        ("ids unsorted", json!([[1, [TOKEN, MAKER]], [3, one]])),
        ("id repeated", json!([[1, [MAKER, MAKER, TOKEN]], [3, one]])),
        (
            "id not in cards",
            json!([[1, two], [3, [DUNGEON_A, "test.zzz_absent"]]]),
        ),
        (
            "one id in two entries",
            json!([[1, two], [3, [DUNGEON_A, TOKEN]]]),
        ),
        ("index of a SetLife edit", json!([[0, two], [3, one]])),
        (
            "index of the other SetLife edit",
            json!([[2, two], [3, one]]),
        ),
        ("spawned card not in its entry", json!([[1, one], [3, two]])),
        (
            "deck card listed as late",
            json!([[1, two], [3, [DUNGEON_A, SPELL]]]),
        ),
    ];
    for (what, late) in cases {
        let mut saved = base.clone();
        saved["lateCards"] = late;
        assert_refused(&saved, what);
    }
}

/// REQ-API-002: a late-dungeon save without the field (the shape of an old save) stays refused.
#[test]
fn req_api_002_late_dungeon_save_without_the_field_is_refused() {
    for venture in [true, false] {
        let (mut e, id) = setup(venture);
        register(&mut e, vec![dungeon(DUNGEON_A)]);
        spawn(&mut e, id, DUNGEON_A, ZoneId::Command);
        let mut saved = assert_reencodes(&e, id);
        assert!(saved.as_object_mut().unwrap().remove("lateCards").is_some());
        assert_refused(&saved, "lateCards removed");
    }
}
