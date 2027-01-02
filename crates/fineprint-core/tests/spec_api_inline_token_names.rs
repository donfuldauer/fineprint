// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Malformed keyword names in inline tokens: no card definition panics the engine, and the
//! name is reported at registration and refused in an override (REQ-ING-007, REQ-ING-008,
//! REQ-ING-009, REQ-ING-010a, REQ-DSL-010, REQ-API-002; issue #426). Black-box: public engine API
//! and DSL JSON only; synthetic cards.

#[path = "spec_api_hand_support.rs"]
mod hand;

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use fineprint_core::api::artifact::CompiledDatabase;
use fineprint_core::api::{CardDatabaseArtifact, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::format::{PolicyAction, RULES_BASELINE};
use fineprint_core::sandbox::{SandboxCommand, SandboxRequest};
use fineprint_core::support::{CardOverride, Change, Selector};
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use hand::support::*;
use hand::{P1, card};
use serde_json::{Value, json};

const SUBJECT: &str = "test.subject";
/// The malformed keyword names: empty, hyphenated, non-ASCII.
const MALFORMED: [&str; 3] = ["", "double-strike", "v\u{f6}l \u{221e}\u{e9}"];
/// Well-formed controls: unknown, and a known keyword phrase.
const WELL_FORMED: [&str; 2] = ["x", "flying"];

// ---------------------------------------------------------------------------------------------
// DSL.

fn token(ability: &str) -> Value {
    json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1},
        "inline": {"abilities": [ability], "cardTypes": ["Artifact"]}})
}
fn free() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{0}"})
}
fn gain() -> Value {
    json!({"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}})
}
fn spell(effect: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": "probe_spell", "effect": [effect]})
}
fn activated(effect: Value) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": "probe_act", "cost": [free()], "effect": [effect]})
}
fn triggered(effect: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": "probe_trig", "effect": [effect],
        "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}}})
}
/// A card holding one ability: a sorcery for a SPELL ability, else an artifact.
fn holder(ability: Value) -> CardDefinitionDSL {
    let kind = if ability["kind"] == "SPELL" {
        "Sorcery"
    } else {
        "Artifact"
    };
    card(SUBJECT, kind, &[], "{0}", json!([ability]))
}

// ---------------------------------------------------------------------------------------------
// Registration.

/// Registers `d` alone; it must not be rejected. Returns its status and faults.
fn register(d: CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![d]);
    assert!(
        report.rejected.is_empty(),
        "a registration fault is not a rejection: {report:?}"
    );
    assert_eq!(report.accepted, vec![SUBJECT.to_string()]);
    support_of(&engine)
}
fn support_of(engine: &RulesEngine) -> (SupportStatus, Vec<String>) {
    let entry = engine
        .get_card_support_report()
        .into_iter()
        .find(|e| e.card_def_id == SUBJECT);
    match entry {
        Some(e) => (e.status, e.faults),
        None => (
            engine.card_definition(SUBJECT).unwrap().support_status,
            vec![],
        ),
    }
}

/// A label, the ability ids a fault may name, and the ability holding the given instruction.
type Shape<'a> = (&'a str, &'a [&'a str], &'a dyn Fn(Value) -> Value);

/// Every shape, with every malformed name, is UNSUPPORTED with a fault naming one of `ids` and
/// the reason.
fn assert_faulted(shapes: &[Shape]) {
    for name in MALFORMED {
        for (how, ids, shape) in shapes {
            let d = holder(shape(token(name)));
            let (status, faults) = catch_unwind(AssertUnwindSafe(|| register(d)))
                .unwrap_or_else(|_| panic!("{how} with {name:?} panicked"));
            assert_eq!(status, SupportStatus::Unsupported, "{how} {name:?}");
            assert!(
                faults.iter().any(|f| {
                    ids.iter().any(|id| f.contains(id)) && f.to_lowercase().contains("keyword")
                }),
                "{how} {name:?}: {faults:?}"
            );
        }
    }
}

/// REQ-ING-009, REQ-ING-010a, REQ-DSL-010, REQ-API-002: a SPELL ability.
#[test]
fn req_ing_009_010a_spell_is_faulted() {
    assert_faulted(&[("spell", &["probe_spell"], &spell)]);
}

/// REQ-ING-009, REQ-ING-010a, REQ-DSL-010, REQ-API-002: an ACTIVATED ability.
#[test]
fn req_ing_009_010a_activated_is_faulted() {
    assert_faulted(&[("activated", &["probe_act"], &activated)]);
}

/// REQ-ING-009, REQ-ING-010a, REQ-DSL-010, REQ-API-002: a TRIGGERED ability.
#[test]
fn req_ing_009_010a_triggered_is_faulted() {
    assert_faulted(&[("triggered", &["probe_trig"], &triggered)]);
}

fn modes(bad: Value) -> Value {
    json!([{"id": "m1", "effect": [gain()]}, {"id": "m2", "effect": [bad]}])
}
fn static_grant(ability: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": "probe_static", "effects": [
        {"type": "CHAR", "layer": "6",
         "affected": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"},
         "modification": {"op": "ADD_ABILITY", "ability": ability}}]})
}

/// REQ-ING-010a: the effect nested in another instruction or in a mode.
#[test]
fn req_ing_010a_nested_instruction_is_faulted() {
    let may =
        |bad: Value| spell(json!({"op": "MAY", "player": {"ref": "CONTROLLER"}, "body": [bad]}));
    let cond = json!({"pred": "COMPARE", "cmp": "LT", "lhs": {"LITERAL": 0},
        "rhs": {"LITERAL": 1}});
    let then = |bad: Value| activated(json!({"op": "IF", "cond": cond, "then": [bad]}));
    let other =
        |bad: Value| triggered(json!({"op": "IF", "cond": cond, "then": [gain()], "else": [bad]}));
    let choose = |bad: Value| {
        spell(
            json!({"op": "CHOOSE_MODE", "chooser": {"ref": "CONTROLLER"}, "min": 1,
            "max": 1, "modes": modes(bad)}),
        )
    };
    let modal = |bad: Value| {
        json!({"kind": "SPELL", "abilityId": "probe_spell", "effect": [],
            "modes": {"min": 1, "max": 1, "modes": modes(bad)}})
    };
    assert_faulted(&[
        ("may", &["probe_spell"], &may),
        ("if then", &["probe_act"], &then),
        ("if else", &["probe_trig"], &other),
        ("choose mode", &["probe_spell"], &choose),
        ("modal ability", &["probe_spell"], &modal),
    ]);
}

/// REQ-ING-010a: the effect in an ability that a STATIC ability grants.
#[test]
fn req_ing_010a_granted_ability_is_faulted() {
    let act = |bad: Value| static_grant(activated(bad));
    let trig = |bad: Value| static_grant(triggered(bad));
    // The fault may name the granting ability or the granted one.
    assert_faulted(&[
        ("granted activated", &["probe_static", "probe_act"], &act),
        ("granted triggered", &["probe_static", "probe_trig"], &trig),
    ]);
}

/// REQ-ING-010a: the effect in a REPLACEMENT ability (`INSTEAD` instructions).
#[test]
fn req_ing_010a_replacement_is_faulted() {
    let replacement = |bad: Value| {
        json!({"kind": "REPLACEMENT", "abilityId": "probe_repl",
            "match": {"event": "ZONE_CHANGE", "affected": {"ref": "SELF"},
                "filters": {"to": "GRAVEYARD"}},
            "replaceWith": [{"op": "INSTEAD", "instructions": [bad]}]})
    };
    assert_faulted(&[("replacement", &["probe_repl"], &replacement)]);
}

// ---------------------------------------------------------------------------------------------
// Override.

/// REQ-ING-007: a bad override, as a full definition and as one ability, is rejected with a
/// reason and changes nothing. A good override of the same shape is accepted.
fn override_refused(shape: fn(Value) -> Value) {
    let old = holder(shape(gain()));
    let ability_id = shape(gain())["abilityId"].as_str().unwrap().to_owned();
    let changes = |effect: Value| {
        let full = Change::Definition(Box::new(holder(shape(effect.clone()))));
        let one = Change::Ability(
            Selector::Id(ability_id.clone()),
            Box::new(serde_json::from_value(shape(effect)).unwrap()),
        );
        [("definition", full), ("ability", one)]
    };
    let submit = |change: Change| {
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(vec![old.clone()]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let before = (
            engine.card_definition(SUBJECT).cloned().unwrap(),
            support_of(&engine),
        );
        let report = engine.register_card_overrides(vec![CardOverride {
            source_id: SUBJECT.into(),
            rules_text_hash: old.source.rules_text_hash.clone(),
            override_source: None,
            change,
            tests: vec![],
        }]);
        (engine, before, report)
    };
    for (how, change) in changes(token("x")) {
        let (_, _, report) = submit(change);
        assert!(report.rejected.is_empty(), "control {how}: {report:?}");
    }
    for name in MALFORMED {
        for (how, change) in changes(token(name)) {
            let (engine, before, report) = catch_unwind(AssertUnwindSafe(|| submit(change)))
                .unwrap_or_else(|_| panic!("{how} with {name:?} panicked"));
            assert!(report.accepted.is_empty(), "{how} {name:?}: {report:?}");
            assert_eq!(report.rejected.len(), 1, "{how} {name:?}: {report:?}");
            assert_eq!(report.rejected[0].card_def_id, SUBJECT);
            assert!(!report.rejected[0].reason.is_empty(), "{how} {name:?}");
            assert_eq!(engine.card_definition(SUBJECT), Some(&before.0), "{how}");
            assert_eq!(support_of(&engine), before.1, "{how} {name:?}");
        }
    }
}

/// REQ-ING-007: overrides of a SPELL ability.
#[test]
fn req_ing_007_spell_override_is_refused() {
    override_refused(spell);
}

/// REQ-ING-007: overrides of an ACTIVATED ability.
#[test]
fn req_ing_007_activated_override_is_refused() {
    override_refused(activated);
}

// ---------------------------------------------------------------------------------------------
// Play.

fn battlefield(engine: &RulesEngine, s: MatchSessionId) -> usize {
    let view = json!(engine.get_omniscient_state(s).unwrap());
    view["zones"]["battlefield"].as_array().unwrap().len()
}

/// What the sandbox path did with the card.
#[derive(Debug)]
struct Played {
    /// The sandbox admitted it and the cast or activation was offered.
    offered: bool,
    /// Permanents created while it resolved.
    created: usize,
}

/// Spawns `d` for player 1 by sandbox in its first main phase (a sorcery in hand, an artifact on
/// the battlefield), casts it or activates it, and passes until the stack is empty or an error.
fn play(d: CardDefinitionDSL) -> Played {
    let spell = d.faces[0].card_types == ["Sorcery"];
    let mut engine = RulesEngine::new();
    let mut cards = library();
    cards.push(d);
    let report = engine.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = cfg();
    config.starting_player = Some(P1);
    // The sandbox admits an UNSUPPORTED card, with a warning, only under this policy.
    config.format.card_policy.on_unsupported = PolicyAction::Warn;
    let s = start(&mut engine, config, 7);
    run_until(&mut engine, s, |q| {
        q.chooser == P1 && matches!(q.payload, ChoicePayload::PriorityAction { .. })
    });
    for _ in 0..50 {
        let view = json!(engine.get_omniscient_state(s).unwrap());
        let q = pending(&engine, s).unwrap();
        if q.chooser == P1
            && matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && view["turnInfo"]["phase"] == "PRECOMBAT_MAIN"
        {
            break;
        }
        step(&mut engine, s);
    }
    let zone = if spell {
        ZoneId::Hand(P1)
    } else {
        ZoneId::Battlefield
    };
    let spawned = engine.execute_sandbox_command(
        s,
        &SandboxRequest {
            command: SandboxCommand::SpawnCard {
                card_def_id: SUBJECT.into(),
                zone,
                position: Position::Top,
                owner: P1,
                controller: P1,
                face_down: false,
            },
            run_sba_and_triggers_after: false,
        },
    );
    let none = Played {
        offered: false,
        created: 0,
    };
    assert!(
        spawned.is_ok(),
        "the sandbox admits it: {:?}",
        spawned.err()
    );
    let before = battlefield(&engine, s);
    // The sandbox command may have replaced the pending request.
    let q = pending(&engine, s).unwrap();
    let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
        return none;
    };
    let action = actions.iter().find(|a| match a {
        ChoiceResponse::InitiateCast { .. } => spell,
        ChoiceResponse::Activate { ability_id, .. } => !spell && ability_id == "probe_act",
        _ => false,
    });
    let Some(action) = action.cloned() else {
        return none;
    };
    if respond(&mut engine, s, q.chooser, q.request_id, action).is_ok() {
        for _ in 0..40 {
            let view = json!(engine.get_omniscient_state(s).unwrap());
            let Ok(Some(q)) = engine.get_pending_choice(s) else {
                break;
            };
            if matches!(q.payload, ChoicePayload::PriorityAction { .. })
                && view["zones"]["stack"] == json!([])
            {
                break;
            }
            let answer = scripted_answer(&q);
            if respond(&mut engine, s, q.chooser, q.request_id, answer).is_err() {
                break;
            }
        }
    }
    Played {
        offered: true,
        created: battlefield(&engine, s).saturating_sub(before),
    }
}

/// REQ-DSL-010, REQ-ING-008: an UNSUPPORTED card can't be used in a normal deck; where the
/// sandbox admits it, casting or activating it does not panic and creates no token.
fn unsupported_play(shape: fn(Value) -> Value) {
    for name in MALFORMED {
        let d = holder(shape(token(name)));
        let mut engine = RulesEngine::new();
        let mut cards = library();
        cards.push(d.clone());
        let report = engine.register_card_definitions(cards);
        assert!(report.rejected.is_empty(), "{report:?}");
        assert_eq!(
            support_of(&engine).0,
            SupportStatus::Unsupported,
            "{name:?}"
        );
        let mut list = SEAT0_DECK.to_vec();
        list.push((SUBJECT, 1));
        let mut config = cfg();
        assert!(
            !engine.validate_deck(&deck(&list), &config.format).valid,
            "{name:?}"
        );
        config.decks[0] = deck(&list);
        assert!(engine.create_match(config, 1).is_err(), "{name:?}");

        let played = catch_unwind(AssertUnwindSafe(|| play(d)))
            .unwrap_or_else(|_| panic!("playing {name:?} panicked"));
        println!("{name:?}: {played:?}");
        assert_eq!(played.created, 0, "{name:?}: no token");
    }
}

/// REQ-DSL-010, REQ-ING-008: the SPELL form.
#[test]
fn req_ing_008_unsupported_spell_is_not_played() {
    unsupported_play(spell);
}

/// REQ-DSL-010, REQ-ING-008: the ACTIVATED form.
#[test]
fn req_ing_008_unsupported_activated_is_not_played() {
    unsupported_play(activated);
}

/// REQ-ING-008, REQ-DSL-010: the well-formed controls register AUTO_PARSED with no faults and,
/// by the same sandbox path, create the token (CR 111.3).
#[test]
fn req_ing_008_well_formed_names_register_and_play() {
    for ability in WELL_FORMED {
        for shape in [spell, activated] {
            let d = holder(shape(token(ability)));
            let (status, faults) = register(d.clone());
            assert_eq!(status, SupportStatus::AutoParsed, "{ability}: {faults:?}");
            assert!(faults.is_empty(), "{ability}: {faults:?}");
            let played = play(d);
            assert!(played.offered, "{ability}: {played:?}");
            assert_eq!(played.created, 1, "{ability}: {played:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Random strings.

fn random_string(rng: &mut Rng) -> String {
    const PIECES: [&str; 24] = [
        "flying",
        "x",
        "ward",
        "first",
        "strike",
        "from",
        "a",
        "Z",
        "7",
        " ",
        "  ",
        "-",
        "_",
        "'",
        "{",
        "}",
        "\u{2014}",
        "\u{221e}",
        "\u{e9}",
        "\u{1f600}",
        "\t",
        "\n",
        "\u{0}",
        ",",
    ];
    (0..rng.below(5))
        .map(|_| PIECES[rng.below(PIECES.len() as u64) as usize])
        .collect()
}

/// REQ-API-002, REQ-ING-009: random ability strings, names and subtypes of an inline token never
/// panic registration; a registered card is AUTO_PARSED without faults or UNSUPPORTED with one.
#[test]
fn req_api_002_random_inline_strings_never_panic() {
    let mut rng = Rng::new(0x0426_0426);
    let bases = [holder(spell(gain())), holder(activated(gain()))];
    let shapes: [fn(Value) -> Value; 2] = [spell, activated];
    let mut registered = 0u32;
    for case in 0..300u32 {
        let abilities: Vec<String> = (0..1 + rng.below(3))
            .map(|_| random_string(&mut rng))
            .collect();
        let name = random_string(&mut rng);
        let subtypes: Vec<String> = (0..rng.below(3)).map(|_| random_string(&mut rng)).collect();
        // Half the cases leave name and subtypes out, so the ability strings are reached.
        let mut inline = json!({"abilities": abilities, "cardTypes": ["Artifact"]});
        if rng.below(2) == 0 {
            inline["name"] = json!(name);
            inline["subtypes"] = json!(subtypes);
        }
        let what = format!("case {case}: {inline}");
        let kind = rng.below(2) as usize;
        let ability = shapes[kind](json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1},
            "inline": inline}));
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let mut d = bases[kind].clone();
            d.faces[0].abilities = vec![serde_json::from_value(ability).ok()?];
            let d = d.seal().ok()?;
            let mut engine = RulesEngine::new();
            let report = engine.register_card_definitions(vec![d]);
            report.rejected.is_empty().then(|| support_of(&engine))
        }))
        .unwrap_or_else(|_| panic!("panicked, {what}"));
        let Some((status, faults)) = outcome else {
            continue;
        };
        registered += 1;
        match status {
            SupportStatus::AutoParsed => assert!(faults.is_empty(), "{what}: {faults:?}"),
            SupportStatus::Unsupported => assert!(!faults.is_empty(), "{what}"),
            other => panic!("{what}: {other:?} {faults:?}"),
        }
    }
    assert!(
        registered > 100,
        "only {registered} cases reached registration"
    );
}

// ---------------------------------------------------------------------------------------------
// Database.

/// Compiles `d`, declared AUTO_PARSED, into a database and registers it on a fresh engine;
/// returns how many cards are usable and how many were set aside without abilities.
fn load_database(mut d: CardDefinitionDSL) -> (usize, usize) {
    d.source.rules_baseline = RULES_BASELINE.into();
    let d = d.seal().unwrap();
    assert_eq!(d.support_status, SupportStatus::AutoParsed);
    let bytes = CompiledDatabase::encode(
        &BTreeMap::from([(SUBJECT.to_string(), d)]),
        &Default::default(),
        &BTreeMap::new(),
        BTreeMap::new(),
        |_| Ok(Vec::new()),
    )
    .expect("the database is built");
    let database = CompiledDatabase::decode(&bytes).expect("the database decodes");
    let mut engine = RulesEngine::new();
    let report = engine.register_card_database(CardDatabaseArtifact::Compiled(Box::new(database)));
    assert!(report.rejected.is_empty(), "{report:?}");
    let card = engine.card_definition(SUBJECT).expect("kept by name");
    if card.support_status == SupportStatus::Unsupported {
        assert!(card.faces.iter().all(|f| f.abilities.is_empty()));
        (0, 1)
    } else {
        (1, 0)
    }
}

/// REQ-API-002, REQ-ING-008, REQ-ING-014: a compiled database that declares such a card AUTO_PARSED
/// isn't believed: the card is set aside, without a panic. A well-formed one is accepted.
#[test]
fn req_api_002_malformed_name_in_a_database_is_set_aside() {
    for shape in [spell, activated, triggered] {
        assert_eq!(load_database(holder(shape(token("x")))), (1, 0), "control");
        for name in MALFORMED {
            let d = holder(shape(token(name)));
            let counts = catch_unwind(AssertUnwindSafe(|| load_database(d)))
                .unwrap_or_else(|_| panic!("database with {name:?} panicked"));
            assert_eq!(counts, (0, 1), "{name:?}");
        }
    }
}
