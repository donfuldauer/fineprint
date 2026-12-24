// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replay logs of matches that made tokens with engine-derived definitions (`inline.<hash>`):
//! they load, and drift detection is not weakened (REQ-API-005, REQ-API-002, REQ-CORE-001,
//! REQ-CORE-004; issue #424). Black-box: public API and DSL JSON only; synthetic cards.

#[path = "spec_api_hand_support.rs"]
mod hand;
#[path = "spec_replay_support.rs"]
mod replay;

use std::collections::BTreeMap;

use fineprint_core::api::{ApiError, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::format::DeckEntry;
use fineprint_core::replay::{
    DriftEntry, ReplayError, ReplayLoadResult, ReplayLog, ReplayRecorder, check_golden,
    load_replay_log,
};
use fineprint_core::sandbox::SandboxCommand;
use fineprint_dsl::card::CardDefinitionDSL;
use hand::support::{self, start};
use hand::{P1, P2, Table, card, of_type, sorcery};
use replay::live_hash;
use serde_json::{Value, json};

const MAKER: &str = "test.maker";

// ---------------------------------------------------------------------------------------------
// DSL.

fn lit(n: u32) -> Value {
    json!({"LITERAL": n})
}

fn create(inline: Value) -> Value {
    json!({"op": "CREATE_TOKEN", "count": lit(1), "inline": inline})
}

fn creature(power: i64, abilities: &[&str]) -> Value {
    json!({"cardTypes": ["Creature"], "colors": ["green"],
        "power": power, "toughness": 3, "abilities": abilities})
}

fn maker_of(effect: Value) -> CardDefinitionDSL {
    sorcery(MAKER, Value::Null, effect, &[])
}

fn maker(power: i64) -> CardDefinitionDSL {
    maker_of(json!([create(creature(power, &["flying"]))]))
}

fn filler() -> CardDefinitionDSL {
    card("test.bear", "Creature", &[], "{0}", json!([]))
}

fn keyword_card(
    id: &str,
    kind: &str,
    subtypes: &[&str],
    keyword: &str,
    params: Value,
) -> CardDefinitionDSL {
    card(
        id,
        kind,
        subtypes,
        "{0}",
        json!([{"kind": "KEYWORD", "abilityId": "k", "keyword": keyword, "params": params}]),
    )
}

// ---------------------------------------------------------------------------------------------
// Matches.

struct Game {
    table: Table,
    defs: Vec<CardDefinitionDSL>,
}

fn game(cards: &[CardDefinitionDSL]) -> Game {
    let list: Vec<_> = cards.iter().map(|c| (c.clone(), 6)).collect();
    let library = 3;
    Game {
        table: Table::new(&list, 2, library),
        defs: cards.to_vec(),
    }
}

/// A match in which each card of `cards` is cast once, in order.
fn cast_each(cards: &[CardDefinitionDSL]) -> Game {
    let mut g = game(cards);
    for c in cards {
        g.table.act(&c.card_def_id, None);
    }
    g
}

fn export(g: &Game) -> ReplayLog {
    g.table
        .engine
        .export_replay_log(g.table.session)
        .expect("export")
}

fn tokens_on_battlefield(e: &dyn IRulesEngine, s: MatchSessionId) -> usize {
    let view = json!(e.get_omniscient_state(s).unwrap());
    let b = view["zones"]["battlefield"].as_array().unwrap();
    b.len()
}

fn derived(log: &ReplayLog) -> Vec<String> {
    log.header
        .definition_hashes
        .keys()
        .filter(|k| k.starts_with("inline."))
        .cloned()
        .collect()
}

fn roundtrip(log: &ReplayLog) -> ReplayLog {
    let bytes = log.encode().expect("encode");
    let back = ReplayLog::decode(&bytes).expect("decode");
    assert_eq!(&back, log);
    back
}

/// A full load into a fresh engine has no drift and ends in the recorded state.
fn assert_loads(log: &ReplayLog, defs: &[CardDefinitionDSL]) -> (RulesEngine, MatchSessionId) {
    let log = roundtrip(log);
    for up_to in [None, Some(log.actions.len())] {
        let mut e = RulesEngine::new();
        let r = load_replay_log(&mut e, &log, defs, up_to).expect("load");
        assert!(r.drift.is_empty(), "{}", r.drift);
        assert_eq!(r.applied_actions, log.actions.len());
        assert_eq!(r.state_hash.as_deref(), Some(log.final_state_hash()));
        assert!(r.unconfirmed_definitions.is_empty(), "{r:?}");
        let s = r.session.expect("session");
        assert_eq!(live_hash(&e, s), log.final_state_hash());
        if up_to.is_some() {
            return (e, s);
        }
    }
    unreachable!()
}

/// [`assert_loads`] of the game's export, which pins at least `inline` derived ids.
fn check(g: &Game, inline: usize) -> ReplayLog {
    let log = export(g);
    let ids = derived(&log);
    println!("derived ids: {ids:?}");
    assert!(
        ids.len() >= inline,
        "expected {inline} derived ids: {ids:?}"
    );
    for id in &ids {
        assert_eq!(id.len(), "inline.".len() + 64, "{id}");
    }
    assert_eq!(
        log.final_state_hash(),
        live_hash(&g.table.engine, g.table.session)
    );
    assert_loads(&log, &g.defs);
    log
}

fn assert_refused(e: &RulesEngine, r: &ReplayLoadResult) {
    assert_eq!(r.session, None);
    assert_eq!(r.applied_actions, 0);
    assert_eq!(r.state_hash, None);
    assert!(r.unconfirmed_definitions.is_empty(), "{r:?}");
    assert_eq!(e.coverage().cards_total, 0, "engine untouched");
    assert_eq!(
        e.get_pending_choice(MatchSessionId(1)),
        Err(ApiError::UnknownSession)
    );
}

fn drift(log: &ReplayLog, defs: &[CardDefinitionDSL], up_to: Option<usize>) -> Vec<DriftEntry> {
    let mut e = RulesEngine::new();
    let r = load_replay_log(&mut e, log, defs, up_to).expect("drift is Ok");
    assert!(!r.drift.is_empty(), "expected drift: {r:?}");
    assert_refused(&e, &r);
    r.drift.entries
}

fn other_hash(h: &str) -> String {
    let mut h = h.to_owned();
    let last = h.pop().unwrap();
    h.push(if last == '0' { '1' } else { '0' });
    h
}

fn bogus() -> String {
    format!("inline.{}", "a".repeat(64))
}

fn with_entry(log: &ReplayLog, id: &str) -> ReplayLog {
    let mut l = log.clone();
    let hash = l.header.definition_hashes.values().next().unwrap().clone();
    assert!(
        l.header
            .definition_hashes
            .insert(id.to_owned(), hash)
            .is_none()
    );
    l
}

fn missing(log: &ReplayLog, id: &str) -> DriftEntry {
    DriftEntry::DefinitionMissing {
        card_def_id: id.to_owned(),
        recorded: log.header.definition_hashes[id].clone(),
    }
}

fn tamper_state(log: &ReplayLog) -> ReplayLog {
    let mut l = log.clone();
    let last = l.state_hashes.len() - 1;
    l.state_hashes[last] = other_hash(&l.state_hashes[last]);
    l
}

// ---------------------------------------------------------------------------------------------
// a-d: every way of making a token.

/// a. REQ-API-005, REQ-CORE-001: an inline token.
#[test]
fn a_req_api_005_inline_token_loads() {
    let g = cast_each(&[maker(2)]);
    assert_eq!(tokens_on_battlefield(&g.table.engine, g.table.session), 1);
    check(&g, 1);
}

/// a. REQ-API-005: several distinct and repeated inline tokens.
#[test]
fn a_req_api_005_several_inline_tokens_load() {
    let spell = maker_of(json!([
        create(creature(1, &[])),
        create(creature(2, &[])),
        create(creature(1, &[]))
    ]));
    let mut g = game(&[spell]);
    g.table.act(MAKER, None);
    g.table.act(MAKER, None);
    check(&g, 2);
}

/// b. REQ-API-005: a copy of an inline token, without and with an exception.
#[test]
fn b_req_api_005_copy_of_inline_token_loads() {
    let copy = |except: Value| {
        let mut c = json!({"op": "CREATE_COPY_TOKEN", "of": of_type("Creature")});
        if !except.is_null() {
            c["except"] = except;
        }
        maker_of(json!([create(creature(2, &[])), c]))
    };
    for except in [Value::Null, json!({"names": ["test.copy"], "power": 4})] {
        let g = cast_each(&[copy(except)]);
        assert_eq!(tokens_on_battlefield(&g.table.engine, g.table.session), 2);
        check(&g, 1);
    }
}

/// b. REQ-API-005: a token copy of a card permanent, without and with an exception.
#[test]
fn b_req_api_005_copy_of_card_loads() {
    for except in [Value::Null, json!({"names": ["test.copy"]})] {
        let mut c = json!({"op": "CREATE_COPY_TOKEN", "of": of_type("Creature")});
        if !except.is_null() {
            c["except"] = except;
        }
        let g = cast_each(&[filler(), maker_of(json!([c]))]);
        assert_eq!(tokens_on_battlefield(&g.table.engine, g.table.session), 2);
        check(&g, 0);
    }
}

/// c. REQ-API-005: predefined vocabulary tokens, amass and incubate.
#[test]
fn c_req_api_005_predefined_tokens_load() {
    for op in [
        json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": "Treasure", "count": lit(1)}),
        json!({"op": "AMASS", "n": lit(2)}),
        json!({"op": "INCUBATE", "n": lit(1)}),
    ] {
        println!("{op}");
        let g = cast_each(&[maker_of(json!([op]))]);
        assert_eq!(tokens_on_battlefield(&g.table.engine, g.table.session), 1);
        check(&g, 0);
    }
}

/// d. REQ-API-005: an inline token whose keyword makes another inline token on entry.
#[test]
fn d_req_api_005_token_made_by_a_tokens_ability_loads() {
    let equipment = json!({"cardTypes": ["Artifact"], "subtypes": ["Equipment"],
        "abilities": ["living weapon"]});
    let g = cast_each(&[maker_of(json!([create(equipment)]))]);
    assert_eq!(
        tokens_on_battlefield(&g.table.engine, g.table.session),
        1,
        "the 0/0 Germ dies"
    );
    check(&g, 2);
}

/// d. REQ-API-005: a token made by the keyword of a card.
#[test]
fn d_req_api_005_token_made_by_a_cards_keyword_loads() {
    let weapon = keyword_card(
        "test.weapon",
        "Artifact",
        &["Equipment"],
        "LIVING_WEAPON",
        json!({}),
    );
    let g = cast_each(&[weapon]);
    assert_eq!(
        tokens_on_battlefield(&g.table.engine, g.table.session),
        1,
        "the 0/0 Germ dies"
    );
    check(&g, 1);
}

// ---------------------------------------------------------------------------------------------
// e: rewound timeline.

/// e. REQ-API-005: a token made and then rewound away, and one made again after the rewind.
#[test]
fn e_req_api_005_rewound_token_loads() {
    let spell = maker(2);
    for again in [false, true] {
        let mut table = Table::rewindable(&[(spell.clone(), 9)], 2, 3);
        table.act(MAKER, None);
        for _ in 0..40 {
            if tokens_on_battlefield(&table.engine, table.session) == 0 {
                break;
            }
            table.sandbox(SandboxCommand::RewindToSnapshot { ticks: 1 });
        }
        assert_eq!(tokens_on_battlefield(&table.engine, table.session), 0);
        if again {
            table.advance_to(1, "MAIN");
            table.act(MAKER, None);
        }
        let g = Game {
            table,
            defs: vec![spell.clone()],
        };
        check(&g, 1);
    }
}

// ---------------------------------------------------------------------------------------------
// f: prefixes.

/// f. REQ-API-005: at every prefix (0 and just before and after the token is made included) the
/// load succeeds and `unconfirmedDefinitions` lists exactly the derived ids not yet made.
#[test]
fn f_req_api_005_prefix_loads_list_unmade_ids() {
    let mut g = game(&[maker(2)]);
    g.table.act(MAKER, None);
    g.table.advance_to(2, "MAIN");
    let log = export(&g);
    let ids = derived(&log);
    assert_eq!(ids.len(), 1, "{ids:?}");
    let mut before = 0;
    let mut after = 0;
    let mut made = false;
    for n in 0..=log.actions.len() {
        let mut e = RulesEngine::new();
        let r = load_replay_log(&mut e, &log, &g.defs, Some(n)).expect("load");
        assert!(r.drift.is_empty(), "{n}: {}", r.drift);
        assert_eq!(r.applied_actions, n);
        assert_eq!(r.state_hash.as_ref(), Some(&log.state_hashes[n]));
        let present = tokens_on_battlefield(&e, r.session.expect("session")) == 1;
        made |= present;
        if made {
            after += 1;
            assert!(r.unconfirmed_definitions.is_empty(), "{n}: {r:?}");
        } else {
            before += 1;
            assert_eq!(r.unconfirmed_definitions, ids, "{n}");
        }
    }
    assert!(before > 0 && after > 0, "{before} {after}");
}

/// f, h. REQ-API-005: several unconfirmed ids are ascending.
#[test]
fn f_req_api_005_unconfirmed_ids_are_ascending() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    let high = format!("inline.{}", "f".repeat(64));
    let low = format!("inline.{}", "0".repeat(64));
    let edited = with_entry(&with_entry(&log, &high), &low);
    let r = load_replay_log(&mut RulesEngine::new(), &edited, &g.defs, Some(0)).unwrap();
    assert!(r.session.is_some(), "{r:?}");
    let mut want = derived(&edited);
    want.sort();
    assert_eq!(want.len(), 3);
    assert_eq!(r.unconfirmed_definitions, want);
}

// ---------------------------------------------------------------------------------------------
// g: export, load, export, load.

/// g. REQ-API-005: a loaded session exports the same log, which loads again.
#[test]
fn g_req_api_005_reexport_loads() {
    let g = cast_each(&[maker(2)]);
    let log = check(&g, 1);
    let (e, s) = assert_loads(&log, &g.defs);
    let again = e.export_replay_log(s).expect("export of a loaded session");
    assert_eq!(again, log);
    assert_loads(&again, &g.defs);
}

/// g. REQ-API-005: a second load into the engine that already loaded the log.
#[test]
fn g_req_api_005_load_twice_into_one_engine() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    let (mut e, _) = assert_loads(&log, &g.defs);
    let r = load_replay_log(&mut e, &log, &g.defs, None).expect("load");
    assert!(r.drift.is_empty(), "{}", r.drift);
    assert_eq!(r.state_hash.as_deref(), Some(log.final_state_hash()));
    let r = load_replay_log(&mut e, &log, &g.defs, Some(0)).expect("prefix load");
    assert!(r.session.is_some());
    assert_eq!(
        r.unconfirmed_definitions,
        derived(&log),
        "not made by this replay yet"
    );
}

// ---------------------------------------------------------------------------------------------
// h, i: bogus and altered derived ids.

/// h. REQ-API-005: a well-formed derived id the match never made.
#[test]
fn h_req_api_005_bogus_derived_id() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    let edited = roundtrip(&with_entry(&log, &bogus()));
    for up_to in [None, Some(edited.actions.len())] {
        assert_eq!(
            drift(&edited, &g.defs, up_to),
            vec![missing(&edited, &bogus())]
        );
    }
    for n in [0, edited.actions.len() - 1] {
        let r = load_replay_log(&mut RulesEngine::new(), &edited, &g.defs, Some(n)).unwrap();
        assert!(r.drift.is_empty(), "{n}: {}", r.drift);
        assert!(r.session.is_some());
        assert_eq!(r.applied_actions, n);
        assert!(r.unconfirmed_definitions.contains(&bogus()), "{n}: {r:?}");
    }
}

/// i. REQ-API-005: a derived id recorded with another hash.
#[test]
fn i_req_api_005_wrong_hash_on_derived_id() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    let id = derived(&log).remove(0);
    let real = log.header.definition_hashes[&id].clone();
    let mut edited = log.clone();
    edited
        .header
        .definition_hashes
        .insert(id.clone(), other_hash(&real));
    let edited = roundtrip(&edited);
    let want = vec![DriftEntry::DefinitionChanged {
        card_def_id: id.clone(),
        recorded: other_hash(&real),
        loaded: real,
    }];
    assert_eq!(drift(&edited, &g.defs, None), want);
    assert_eq!(drift(&edited, &g.defs, Some(edited.actions.len())), want);
    let r = load_replay_log(&mut RulesEngine::new(), &edited, &g.defs, Some(0)).unwrap();
    assert!(r.drift.is_empty(), "{}", r.drift);
    assert_eq!(r.unconfirmed_definitions, vec![id]);
}

/// h, i. REQ-API-005: other drift is reported before playback and names no derived id; playback
/// errors stay errors.
#[test]
fn h_req_api_005_other_drift_and_playback_errors() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    let mut old = tamper_state(&with_entry(&log, &bogus()));
    old.header.engine_version = "0.0.0-test".to_owned();
    let entries = drift(&old, &g.defs, None);
    assert!(
        matches!(entries.as_slice(), [DriftEntry::EngineVersion { .. }]),
        "{entries:?}"
    );
    for l in [
        tamper_state(&log),
        tamper_state(&with_entry(&log, &bogus())),
    ] {
        let r = load_replay_log(&mut RulesEngine::new(), &l, &g.defs, None);
        assert!(matches!(r, Err(ReplayError::Diverged { .. })), "{r:?}");
    }
}

/// h. REQ-API-005: a derived-looking id named by a deck (main, sideboard or command zone) is an
/// ordinary id, reported before playback.
#[test]
fn h_req_api_005_deck_named_inline_id_is_ordinary() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    for zone in 0..3 {
        let mut l = tamper_state(&with_entry(&log, &bogus()));
        let entry = DeckEntry {
            card_def_id: bogus(),
            count: 1,
        };
        let deck = &mut l.decks[0];
        match zone {
            0 => deck.main.push(entry),
            1 => deck.sideboard.push(entry),
            _ => deck.command_zone.push(bogus()),
        }
        assert_eq!(
            drift(&l, &g.defs, None),
            vec![missing(&l, &bogus())],
            "{zone}"
        );
        assert_eq!(
            drift(&l, &g.defs, Some(0)),
            vec![missing(&l, &bogus())],
            "{zone}"
        );
    }
}

/// h. REQ-API-005: a derived-looking id that the supplied database defines is compared before
/// playback like any other.
#[test]
fn h_req_api_005_supplied_inline_id_is_ordinary() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    let supplied = card(&bogus(), "Creature", &[], "{0}", json!([]));
    let edited = tamper_state(&with_entry(&log, &bogus()));
    let mut defs = g.defs.clone();
    defs.push(supplied.clone());
    assert_eq!(
        drift(&edited, &defs, None),
        vec![DriftEntry::DefinitionChanged {
            card_def_id: bogus(),
            recorded: edited.header.definition_hashes[&bogus()].clone(),
            loaded: supplied.definition_hash,
        }]
    );
}

// ---------------------------------------------------------------------------------------------
// j, k: the card holding the template.

/// j. REQ-API-005: a changed token template is drift of the card holding it.
#[test]
fn j_req_api_005_changed_template_is_reported() {
    for (old, new) in [
        (maker(2), maker(4)),
        (maker(2), maker_of(json!([create(creature(2, &["haste"]))]))),
    ] {
        let g = cast_each(std::slice::from_ref(&old));
        let log = export(&g);
        for up_to in [None, Some(0), Some(log.actions.len())] {
            assert_eq!(
                drift(&log, std::slice::from_ref(&new), up_to),
                vec![DriftEntry::DefinitionChanged {
                    card_def_id: MAKER.to_owned(),
                    recorded: old.definition_hash.clone(),
                    loaded: new.definition_hash.clone(),
                }]
            );
        }
    }
}

/// k. REQ-API-005: a missing template card is reported as missing.
#[test]
fn k_req_api_005_missing_template_card_is_reported() {
    let g = cast_each(&[filler(), maker(2)]);
    let log = export(&g);
    for up_to in [None, Some(0)] {
        assert_eq!(drift(&log, &[filler()], up_to), vec![missing(&log, MAKER)]);
    }
}

// ---------------------------------------------------------------------------------------------
// l: malformed shapes.

/// l. REQ-API-005, R12: ids that only resemble derived ids are ordinary ids.
#[test]
fn l_req_api_005_malformed_inline_ids_are_ordinary() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    let a = |n: usize| "a".repeat(n);
    for id in [
        format!("inline.{}", "A".repeat(64)),
        format!("inline.{}A", a(63)),
        format!("inline.{}g", a(63)),
        format!("inline.{}", a(63)),
        format!("inline.{}", a(65)),
        format!("inline.{}", a(10_000)),
        format!("inline.{}\u{e9}", a(62)),
        format!("inline.{}.", a(63)),
        "inline.".to_owned(),
        "inline".to_owned(),
        format!("Inline.{}", a(64)),
        format!("inline{}", a(65)),
        format!("x.inline.{}", a(64)),
    ] {
        // The broken checkpoint shows that the report comes before playback.
        let l = tamper_state(&with_entry(&log, &id));
        for up_to in [None, Some(0)] {
            assert_eq!(drift(&l, &g.defs, up_to), vec![missing(&l, &id)], "{id}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// m: both exporters.

/// Creates a match of ten [`maker`]s and casts two; works on any engine.
fn drive(e: &mut dyn IRulesEngine) -> MatchSessionId {
    let mut config = support::cfg();
    config.format.banlist_ref = None;
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.starting_hand_size = 7;
    config.starting_player = Some(P1);
    config.decks = vec![support::deck(&[(MAKER, 10)]); 2];
    let s = start(e, config, 7);
    let mut casts = 0;
    for _ in 0..300 {
        let q = e.get_pending_choice(s).unwrap().expect("pending");
        let view = json!(e.get_omniscient_state(s).unwrap());
        let mut answer = support::scripted_answer(&q);
        if let ChoicePayload::PriorityAction { actions, .. } = &q.payload
            && q.chooser == P1
            && view["zones"]["stack"] == json!([])
            && view["turnInfo"]["phase"] == "PRECOMBAT_MAIN"
        {
            if casts == 2 {
                return s;
            }
            answer = actions
                .iter()
                .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                .expect("a cast is offered")
                .clone();
            casts += 1;
        }
        support::respond(e, s, q.chooser, q.request_id, answer).expect("accepted");
    }
    panic!("not driven");
}

/// m. REQ-API-005: the engine's and the recorder's exports both load.
#[test]
fn m_req_api_005_engine_and_recorder_exports_load() {
    let spell = maker(2);
    let mut engine = RulesEngine::new();
    assert!(
        engine
            .register_card_definitions(vec![spell.clone()])
            .rejected
            .is_empty()
    );
    let s = drive(&mut engine);
    let from_engine = engine.export_replay_log(s).expect("engine export");

    let mut recorder = ReplayRecorder::new(RulesEngine::new());
    assert!(
        recorder
            .register_card_definitions(vec![spell.clone()])
            .rejected
            .is_empty()
    );
    let s = drive(&mut recorder);
    let from_recorder = recorder.export_replay_log(s).expect("recorder export");

    for log in [&from_engine, &from_recorder] {
        assert_eq!(tokens_in_log(log), 1);
        assert_loads(log, std::slice::from_ref(&spell));
    }
    assert_eq!(
        from_engine.final_state_hash(),
        from_recorder.final_state_hash()
    );
    assert_eq!(
        from_engine.header.definition_hashes,
        from_recorder.header.definition_hashes
    );

    // A recorder can also be the engine that loads.
    let mut loader = ReplayRecorder::new(RulesEngine::new());
    let r = load_replay_log(&mut loader, &from_engine, &[spell], None).expect("load");
    assert!(r.drift.is_empty(), "{}", r.drift);
    assert!(r.session.is_some());
}

fn tokens_in_log(log: &ReplayLog) -> usize {
    derived(log).len()
}

// ---------------------------------------------------------------------------------------------
// n: save, restore, fork.

/// Casts a second maker in `s` and returns the resulting state hash.
fn play_on(table: &mut Table, s: MatchSessionId) -> String {
    let original = table.session;
    table.session = s;
    let before = tokens_on_battlefield(&table.engine, s);
    table.act(MAKER, None);
    assert_eq!(tokens_on_battlefield(&table.engine, s), before + 1);
    let hash = live_hash(&table.engine, s);
    table.session = original;
    hash
}

/// n. REQ-CORE-004, REQ-API-002: a match holding inline tokens is saved, restored and forked,
/// plain and determinized, and played on.
#[test]
fn n_req_core_004_restore_and_fork_with_inline_tokens() {
    let mut g = cast_each(&[maker(2)]);
    let s = g.table.session;
    let hash = live_hash(&g.table.engine, s);

    let restored = g.table.restored();
    assert_eq!(live_hash(&g.table.engine, restored), hash);
    let saved = g.table.engine.serialize_state(s).unwrap();
    let mut fresh = RulesEngine::new();
    assert!(
        fresh
            .register_card_definitions(g.defs.clone())
            .rejected
            .is_empty()
    );
    let other = fresh.deserialize_state(&saved).expect("restore elsewhere");
    assert_eq!(live_hash(&fresh, other), hash);

    let plain = g.table.fork(None, &[]);
    assert_eq!(live_hash(&g.table.engine, plain), hash);
    let blind = g.table.fork(Some(P1), &[(MAKER, 9)]);
    assert_eq!(tokens_on_battlefield(&g.table.engine, blind), 1);
    let blind2 = g.table.fork(Some(P2), &[(MAKER, 9)]);
    assert_eq!(tokens_on_battlefield(&g.table.engine, blind2), 1);

    let played = play_on(&mut g.table, restored);
    assert_eq!(play_on(&mut g.table, plain), played);
    play_on(&mut g.table, blind);
    g.table.session = other_session(&mut g.table, fresh, other, s);
}

/// Plays on in the second engine, then puts the first back.
fn other_session(
    table: &mut Table,
    fresh: RulesEngine,
    other: MatchSessionId,
    original: MatchSessionId,
) -> MatchSessionId {
    let first = std::mem::replace(&mut table.engine, fresh);
    table.session = other;
    table.act(MAKER, None);
    assert_eq!(tokens_on_battlefield(&table.engine, other), 2);
    table.engine = first;
    original
}

/// n. REQ-CORE-004: a restored copy of a replayed session.
#[test]
fn n_req_core_004_loaded_session_restores_and_forks() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    let (mut e, s) = assert_loads(&log, &g.defs);
    let saved = e.serialize_state(s).expect("serialize");
    let restored = e.deserialize_state(&saved).expect("restore");
    assert_eq!(live_hash(&e, restored), log.final_state_hash());
    let fork = e.fork_match(s, Default::default()).expect("fork");
    assert_eq!(live_hash(&e, fork), log.final_state_hash());
}

// ---------------------------------------------------------------------------------------------
// o: golden check.

/// o. REQ-API-005, REQ-CORE-001: `check_golden` on a log with inline tokens.
#[test]
fn o_req_api_005_check_golden() {
    let g = cast_each(&[maker(2)]);
    let log = export(&g);
    assert!(!derived(&log).is_empty());
    let json: Vec<Vec<u8>> = g
        .defs
        .iter()
        .map(|d| serde_json::to_vec(d).unwrap())
        .collect();
    let cards: Vec<&[u8]> = json.iter().map(Vec::as_slice).collect();
    let report = check_golden(&log.encode().unwrap(), &cards, 3).expect("golden check");
    assert_eq!(report.actions, log.actions.len());
    assert_eq!(report.final_state_hash, log.final_state_hash());

    let changed = serde_json::to_vec(&maker(4)).unwrap();
    let r = check_golden(&log.encode().unwrap(), &[&changed], 1);
    assert!(matches!(r, Err(ReplayError::Drift(_))), "{r:?}");
}

/// Header hashes are a function of the match alone (REQ-CORE-001).
#[test]
fn req_core_001_derived_ids_are_deterministic() {
    let header =
        || -> BTreeMap<String, String> { export(&cast_each(&[maker(2)])).header.definition_hashes };
    assert_eq!(header(), header());
}
