// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;
use crate::api::IRulesEngine;
use crate::format::{CardPolicy, DeckEntry, DeckSubmission, PolicyAction, preset};
use crate::sandbox::{SandboxCommand, SandboxComponents, SandboxHost, StateSandboxHost};
use crate::state::GameState;
use crate::zones::{Position, ZoneId};
use fineprint_base::ids::PlayerId;
use serde_json::json;

fn card() -> CardDefinitionDSL {
    let mut d = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"
    ))
    .unwrap();
    d.source.rules_baseline = RULES_BASELINE.into();
    d.seal().unwrap()
}

fn engine(d: &CardDefinitionDSL) -> RulesEngine {
    let mut e = RulesEngine::new();
    assert!(
        e.register_card_definitions(vec![d.clone()])
            .rejected
            .is_empty()
    );
    e
}

fn submission(d: &CardDefinitionDSL) -> CardOverride {
    CardOverride {
        source_id: d.card_def_id.clone(),
        rules_text_hash: d.source.rules_text_hash.clone(),
        override_source: Some("client".into()),
        change: Change::TestsOnly,
        tests: vec![],
    }
}

fn scenario(d: &CardDefinitionDSL, power: i64) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "pzlVersion":1,"title":"subject characteristics","requirements":["REQ-ING-010"],"cr":[],
        "format":"testformat","rulesBaseline":RULES_BASELINE,
        "cardDatabase":{"version":"1","definitionHashes":{(d.card_def_id.clone()):d.definition_hash}},
        "prngSeed":1,"players":[{"id":"p1","life":20},{"id":"p2","life":20}],
        "battlefield":[{"id":"o","owner":"p1","card":d.card_def_id}],"stack":[],
        "turn":{"number":1,"activePlayer":"p1","phase":"PRECOMBAT_MAIN","step":"MAIN"},
        "priority":"p1","script":[],
        "assertions":[{"kind":"characteristics","object":"o","expect":{"power":power}}]
    })).unwrap()
}

/// REQ-ING-010, CR 608.2m, 725.1b. A resolving instant or sorcery can leave the stack before the
/// last step of its resolution. That is no fault of the engine.
#[test]
fn smoke_accepts_a_spell_that_moves_itself() {
    for kind in ["Instant", "Sorcery"] {
        for effect in [
            json!({"op":"NATIVE_EFFECT","id":"native.turn.end_turn","version":1,"params":{}}),
            json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}),
            json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"HAND"}),
        ] {
            let mut d = card();
            let f = &mut d.faces[0];
            f.card_types = vec![kind.into()];
            f.subtypes.clear();
            f.power = None;
            f.toughness = None;
            f.abilities = vec![
                serde_json::from_value(json!({"kind":"SPELL","abilityId":"run","effect":[effect]}))
                    .unwrap(),
            ];
            let d = d.seal().unwrap();
            let e = engine(&d);
            assert_ne!(
                e.card_definition(&d.card_def_id).unwrap().support_status,
                SupportStatus::Unsupported,
                "{kind} {effect}"
            );
            assert!(e.get_card_support_report()[0].faults.is_empty());
        }
    }
}

/// REQ-ING-008, REQ-ING-010. Only an actual pass promotes, and replacing tests rechecks.
#[test]
fn passing_tests_control_tournament_admission() {
    let d = card();
    let mut e = engine(&d);
    let mut f = preset("open-duel").unwrap();
    f.banlist_ref = None;
    f.deck.min_main = 1;
    f.card_policy = CardPolicy::tournament();
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: vec![DeckEntry {
            card_def_id: d.card_def_id.clone(),
            count: 1,
        }],
        sideboard: vec![],
    };
    assert!(!e.validate_deck(&deck, &f).valid);
    let mut change = submission(&d);
    let test = scenario(&d, 2);
    change.tests.push(test.clone());
    let r = e.register_card_overrides(vec![change.clone()]);
    assert_eq!(
        r.coverage.verified,
        1,
        "{r:?} {:?}",
        e.get_card_support_report()
    );
    assert_eq!(
        e.card_definition(&d.card_def_id)
            .unwrap()
            .source
            .verified_by,
        Some(vec![sha256(&test).to_hex()])
    );
    assert!(e.get_card_support_report().is_empty());
    assert!(e.validate_deck(&deck, &f).valid);
    change.tests.push(scenario(&d, 3));
    assert_eq!(e.register_card_overrides(vec![change]).coverage.verified, 0);
    assert!(!e.get_card_support_report()[0].faults.is_empty());
    assert!(!e.validate_deck(&deck, &f).valid);
}

/// REQ-ING-008. Property across forged provenance, status, malformed tests and vacuous assertions.
#[test]
fn adversarial_submissions_cannot_declare_verified() {
    let d = card();
    for mask in 0..64u8 {
        let mut forged = d.clone();
        if mask & 1 != 0 {
            forged.source.verified_by = Some(vec!["0".repeat(64)]);
        }
        if mask & 2 != 0 {
            forged.support_status = SupportStatus::Verified;
        }
        if mask & 4 != 0 {
            forged.source.origin = Origin::ClientOverride;
        }
        let forged = forged.seal().unwrap();
        let mut e = RulesEngine::new();
        assert_eq!(
            e.register_card_definitions(vec![forged.clone()])
                .coverage
                .verified,
            0
        );
        let mut e = engine(&d);
        let mut change = submission(&d);
        change.change = Change::Definition(Box::new(forged));
        if mask & 8 != 0 {
            change.tests.push(vec![mask]);
        }
        if mask & 16 != 0 {
            change.tests.push(scenario(&d, 4));
        }
        if mask & 32 != 0 {
            let mut value: serde_json::Value = serde_json::from_slice(&scenario(&d, 2)).unwrap();
            value["assertions"] = json!([{"kind":"life","player":"p1","equals":20}]);
            change.tests.push(serde_json::to_vec(&value).unwrap());
        }
        let report = e.register_card_overrides(vec![change]);
        assert!(report.rejected.is_empty(), "{report:?}");
        assert_eq!(report.coverage.verified, 0);
        assert!(
            e.card_definition(&d.card_def_id)
                .unwrap()
                .source
                .verified_by
                .is_none()
        );
    }
}

/// REQ-ING-007, REQ-ING-016. Lint and smoke failures preserve the old definition.
#[test]
fn lint_and_smoke_rejections_are_atomic() {
    let d = card();
    let mut e = engine(&d);
    for reason in ["FPL-COLOR-IDENTITY", "smoke test"] {
        let mut bad = d.clone();
        if reason.starts_with("FPL") {
            bad.color_identity = fineprint_dsl::card::ColorBitmask::NONE;
        } else {
            bad.faces[0].card_types = vec!["Unknown".into()];
        }
        let mut change = submission(&d);
        change.change = Change::Definition(Box::new(bad.seal().unwrap()));
        let report = e.register_card_overrides(vec![change]);
        assert!(report.rejected[0].reason.contains(reason), "{report:?}");
        assert_eq!(e.card_definition(&d.card_def_id), Some(&d));
    }
}

/// REQ-ING-007, REQ-ING-016. Stale overrides stay partial across submissions.
#[test]
fn stale_and_current_overrides() {
    let d = card();
    let mut e = engine(&d);
    for stale in [true, true, false] {
        let mut def = d.clone();
        if stale {
            def.source.rules_text_hash = "1".repeat(64);
        }
        let mut change = submission(&def);
        change.change = Change::Definition(Box::new(def.seal().unwrap()));
        let report = e.register_card_overrides(vec![change]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let effective = e.card_definition(&d.card_def_id).unwrap();
        assert_eq!(effective.source.origin, Origin::ClientOverride);
        assert_eq!(effective.source.override_source.as_deref(), Some("client"));
        assert_eq!(effective.support_status == SupportStatus::Partial, stale);
        assert_eq!(e.get_card_support_report()[0].stale, stale);
    }
}

/// REQ-ING-007, REQ-ING-016. Both forms of partial patch, sorted report and exact residue.
#[test]
fn ability_patch_and_report() {
    let d = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/keywords/flier_2_2.json"
    ))
    .unwrap();
    let mut e = engine(&d);
    for selector in [Selector::Id("a0".into()), Selector::Span(0, (0, 0))] {
        let mut a = d.faces[0].abilities[0].clone();
        if let AbilityAST::Keyword(k) = &mut a {
            k.keyword = "VIGILANCE".into();
        }
        let mut c = submission(&d);
        c.change = Change::Ability(selector, Box::new(a.clone()));
        let r = e.register_card_overrides(vec![c]);
        assert!(r.rejected.is_empty(), "{r:?}");
        assert_eq!(
            e.card_definition(&d.card_def_id).unwrap().faces[0].abilities[0],
            a
        );
    }
    let mut partial = d;
    partial.faces[0].abilities.clear();
    partial.support_status = SupportStatus::Partial;
    partial.card_def_id = "a".into();
    e.register_card_definitions(vec![partial.seal().unwrap()]);
    let report = e.get_card_support_report();
    assert_eq!(report[0].card_def_id, "a");
    assert_eq!(report[0].residue[0].text_span, (0, 0));
    assert_eq!(
        serde_json::to_vec(&report).unwrap(),
        serde_json::to_vec(&e.get_card_support_report()).unwrap()
    );
}

/// REQ-ING-008. Sandbox explicit admission forces a warning.
#[test]
fn sandbox_policy() {
    let mut d = card();
    d.support_status = SupportStatus::Unsupported;
    let d = d.seal().unwrap();
    let e = engine(&d);
    let player = PlayerId::new(1);
    let cmd = SandboxCommand::SpawnCard {
        card_def_id: d.card_def_id,
        zone: ZoneId::Battlefield,
        position: Position::Top,
        owner: player,
        controller: player,
        face_down: false,
    };
    let mut policy = CardPolicy::casual();
    let mut host = StateSandboxHost::new(SandboxComponents::new(GameState::new(1, 2, 20).unwrap()))
        .with_card_policy(&e, policy.clone());
    assert!(host.apply(&cmd).is_err());
    policy.on_unsupported = PolicyAction::Warn;
    host = host.with_card_policy(&e, policy);
    assert!(host.apply(&cmd).is_ok());
    assert_eq!(
        host.support_warnings().values().next(),
        Some(&SupportStatus::Unsupported)
    );
}

/// REQ-ING-007, REQ-ING-008. Reimporting a new text hash invalidates earlier evidence.
#[test]
fn database_refresh_revokes_stale_override() {
    let mut d = card();
    let mut e = engine(&d);
    let mut c = submission(&d);
    c.change = Change::Definition(Box::new(d.clone()));
    assert!(e.register_card_overrides(vec![c]).rejected.is_empty());
    let effective = e.card_definition(&d.card_def_id).unwrap();
    let mut test = submission(effective);
    test.tests.push(scenario(effective, 2));
    assert_eq!(e.register_card_overrides(vec![test]).coverage.verified, 1);
    assert_eq!(
        e.register_card_definitions(vec![d.clone()])
            .coverage
            .verified,
        1
    );
    d.source.rules_text_hash = "2".repeat(64);
    let report = e.register_card_database(crate::api::CardDatabaseArtifact::InMemory {
        database_version: "next".into(),
        cards: vec![d.seal().unwrap()],
    });
    assert_eq!(report.coverage.partial, 1);
    assert_eq!(report.coverage.verified, 0);
    assert!(e.get_card_support_report()[0].stale);
}

/// REQ-ING-008. Match payloads cannot confer verification on a fresh engine.
#[test]
fn restored_session_needs_evidence() {
    let d = card();
    let mut e = engine(&d);
    let mut c = submission(&d);
    c.tests.push(scenario(&d, 2));
    assert_eq!(e.register_card_overrides(vec![c]).coverage.verified, 1);
    let mut format = preset("open-duel").unwrap();
    format.banlist_ref = None;
    format.deck.min_main = 4;
    format.starting_hand_size = 2;
    format.card_policy = CardPolicy::tournament();
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: vec![DeckEntry {
            card_def_id: d.card_def_id,
            count: 4,
        }],
        sideboard: vec![],
    };
    let id = e
        .create_match(
            crate::api::MatchConfig {
                format,
                decks: vec![deck.clone(), deck],
                starting_player: Some(PlayerId::new(1)),
            },
            1,
        )
        .unwrap();
    let bytes = e.serialize_state(id).unwrap();
    assert!(e.deserialize_state(&bytes).is_ok());
    assert!(RulesEngine::new().deserialize_state(&bytes).is_err());
}

/// REQ-ING-010, REQ-ING-016. Unsupported casts give an actionable report instead of silent admission.
#[test]
fn parser_smoke_fault() {
    let mut d = card();
    d.faces[0].card_types.clear();
    let e = engine(&d.seal().unwrap());
    let report = e.get_card_support_report();
    assert_eq!(report[0].status, SupportStatus::Unsupported);
    assert!(report[0].faults[0].starts_with("smoke test:"));
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-010. The real resolver must cause the
/// asserted observation. Unchanged life and the normal zone change prove nothing.
#[test]
fn only_an_effect_specific_spell_scenario_promotes() {
    let mut d = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/spells/burn_3_any_target.json"
    ))
    .unwrap();
    // Move the effect and its target into a mode to exercise both bindings.
    let AbilityAST::Spell(ability) = &mut d.faces[0].abilities[0] else {
        panic!("expected a spell")
    };
    ability.modes = Some(fineprint_dsl::ability::ModeSetAST {
        max_value: None,
        different_targets: None,
        or_none: None,
        once_group: None,
        once_per: None,
        conditional: None,
        x_bound: None,
        random: None,
        repeats_allowed: None,
        min: 1,
        max: 1,
        modes: vec![fineprint_dsl::ability::ModeAST {
            cost: None,
            id: "first".into(),
            targets: ability.targets.take(),
            effect: std::mem::take(&mut ability.effect),
        }],
    });
    let d = d.seal().unwrap();
    let mut e = engine(&d);
    assert_eq!(
        e.coverage().auto_parsed,
        1,
        "{:?}",
        e.get_card_support_report()
    );
    let mut c = submission(&d);
    c.change = Change::Definition(Box::new(d.clone()));
    let accepted = e.register_card_overrides(vec![c]);
    assert!(accepted.rejected.is_empty(), "{accepted:?}");
    let subject = e.card_definition(&d.card_def_id).unwrap();
    let mut s: serde_json::Value = serde_json::from_slice(&scenario(subject, 0)).unwrap();
    s["stack"] = s["battlefield"].take();
    s["battlefield"] = json!([]);
    s["script"] = json!([{"answer":{"type":"PASS_PRIORITY"}},{"answer":{"type":"PASS_PRIORITY"}}]);
    let mut c = submission(subject);
    for (player, value, verified) in [("p2", 17, 1), ("p1", 20, 0), ("p2", 19, 0)] {
        s["assertions"] = json!([{"kind":"life","player":player,"equals":value}]);
        c.tests = vec![serde_json::to_vec(&s).unwrap()];
        let report = e.register_card_overrides(vec![c.clone()]);
        assert_eq!(
            report.coverage.verified,
            verified,
            "{report:?} {:?}",
            e.get_card_support_report()
        );
    }
}

/// REQ-ING-007, REQ-ING-008. Invalid keys and forged test metadata never confer support.
#[test]
fn invalid_keys_and_untrusted_suites() {
    let d = card();
    let mut e = engine(&d);
    let mut c = submission(&d);
    c.rules_text_hash = "broken".into();
    let mut stale = submission(&d);
    stale.rules_text_hash = "b".repeat(64);
    let mut mismatch = stale.clone();
    mismatch.change = Change::Definition(Box::new(d.clone()));
    let r = e.register_card_overrides(vec![c, stale, mismatch]);
    assert_eq!(r.rejected.len(), 3);
    assert!(r.rejected[0].reason.contains("rulesTextHash"));
    assert!(r.rejected[1].reason.contains("current"));
    assert!(r.rejected[2].reason.contains("mismatch"));
    let mut wrong: serde_json::Value = serde_json::from_slice(&scenario(&d, 2)).unwrap();
    wrong["rulesBaseline"] = json!("test-other-baseline");
    for (tests, why) in [
        (vec![vec![]; 257], "too many"),
        (vec![serde_json::to_vec(&wrong).unwrap()], "baseline"),
    ] {
        let mut c = submission(&d);
        c.tests = tests;
        let result = e.register_card_overrides(vec![c]);
        assert_eq!(result.coverage.verified, 0);
        assert!(e.get_card_support_report()[0].faults[0].contains(why));
    }
}

/// REQ-ING-010. Availability across explicit zones, unsupported zones, and conflicting IDs.
#[test]
fn smoke_checks_declared_zones_and_ids() {
    use fineprint_dsl::expr::Zone;
    let mut d = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/keywords/flier_2_2.json"
    ))
    .unwrap();
    let mut a = d.faces[0].abilities.remove(0);
    let AbilityAST::Keyword(k) = &mut a else {
        panic!("expected keyword")
    };
    k.base.functions_in = Some(vec![
        Zone::Library,
        Zone::Hand,
        Zone::Battlefield,
        Zone::Graveyard,
        Zone::Stack,
        Zone::Exile,
        Zone::Command,
    ]);
    d.faces[0].abilities.push(a.clone());
    smoke::run(&d).unwrap();
    d.faces[0].abilities.push(a.clone());
    assert!(smoke::run(&d).unwrap_err().contains("duplicate"));
    let AbilityAST::Keyword(k) = &mut a else {
        panic!("expected keyword")
    };
    k.base.functions_in = Some(vec![Zone::Ante]);
    d.faces[0].abilities = vec![a];
    assert!(smoke::run(&d).unwrap_err().contains("functionsIn"));
}

/// REQ-ING-008, REQ-ING-010. Changing an interaction card invalidates dependent evidence.
#[test]
fn pinned_interaction_definition() {
    let d = card();
    let mut e = engine(&d);
    let mut other = card();
    other.card_def_id = "test.interaction".into();
    let other = other.seal().unwrap();
    e.register_card_definitions(vec![other.clone()]);
    let mut s: serde_json::Value = serde_json::from_slice(&scenario(&d, 2)).unwrap();
    s["cardDatabase"]["definitionHashes"][&other.card_def_id] = json!(other.definition_hash);
    s["battlefield"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"second","owner":"p2","card":other.card_def_id}));
    let mut c = submission(&d);
    c.tests.push(serde_json::to_vec(&s).unwrap());
    let report = e.register_card_overrides(vec![c]);
    assert_eq!(
        report.coverage.verified,
        1,
        "{:?}",
        e.get_card_support_report()
    );
    let mut update = submission(&other);
    update.change = Change::Definition(Box::new(other));
    assert_eq!(e.register_card_overrides(vec![update]).coverage.verified, 0);
    assert!(
        e.get_card_support_report()
            .iter()
            .any(|r| r.card_def_id == d.card_def_id && r.faults[0].contains("interaction"))
    );
}

/// REQ-ING-010. The API host's opening-action markers have no expansion or params.
/// Validate both host forms of a plot cost without letting bad keywords through.
#[test]
fn smoke_respects_host_keyword_forms() {
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    for (name, params, ok) in [
        ("BEGIN_ON_BATTLEFIELD", json!({}), true),
        ("REVEAL_FROM_OPENING_HAND", json!({}), true),
        ("REVEAL_FROM_OPENING_HAND", json!({"bad":1}), false),
        ("PLOT", json!({"cost":"{0}"}), true),
        (
            "PLOT",
            json!({"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}),
            true,
        ),
        ("PLOT", json!({"cost":"?"}), false),
        ("FORETELL", json!({"cost":"{1}"}), true),
        ("UNKNOWN_MARKER", json!({}), false),
    ] {
        let mut d = card();
        let mut k = KeywordInstanceAST::new(AbilityBase::new("opening"), name);
        k.params = Some(serde_json::from_value(params).unwrap());
        d.faces[0].abilities.push(AbilityAST::Keyword(k));
        let result = smoke::run(&d);
        assert_eq!(result.is_ok(), ok, "{name}: {result:?}");
    }
}

/// An instant that marks 1 damage on, or does nothing to, one target `selector` picks.
fn targeting(selector: serde_json::Value, effect: serde_json::Value) -> CardDefinitionDSL {
    let mut d = card();
    let f = &mut d.faces[0];
    f.card_types = vec!["Instant".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.abilities = vec![
        serde_json::from_value(json!({"kind":"SPELL","abilityId":"run",
            "targets":[{"slot":0,"min":1,"max":1,"selector":selector}],"effect":[effect]}))
        .unwrap(),
    ];
    d.seal().unwrap()
}

fn has_type(name: &str) -> serde_json::Value {
    json!({"pred":"HAS_CARD_TYPE","value":{"name":name}})
}

fn zoned(zone: &str, mut pred: serde_json::Value) -> serde_json::Value {
    pred["zones"] = json!([zone]);
    pred
}

/// REQ-ING-010a, CR 601.2c. A creature target is the same requirement written either way,
/// alone or inside a conjunction, for a permanent and for a spell.
#[test]
fn req_ing_010a_smoke_recognises_creature_targets() {
    let small = json!({"pred":"POWER","cmp":"LE","value":{"LITERAL":3}});
    for creature in [json!({"pred":"IS_CREATURE"}), has_type("Creature")] {
        let nested = json!({"op":"AND","conditions":[creature, small]});
        for pred in [
            creature.clone(),
            json!({"op":"AND","conditions":[creature, small]}),
            json!({"op":"AND","conditions":[small, nested]}),
            json!({"op":"AND","conditions":[
                creature, {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]}),
        ] {
            for (zone, op) in [("BATTLEFIELD", "DESTROY"), ("STACK", "COUNTER_SPELL")] {
                let d = targeting(
                    zoned(zone, pred.clone()),
                    json!({"op":op,"objects":{"ref":"TARGET","slot":0}}),
                );
                assert_eq!(smoke::run(&d), Ok(()), "{zone} {pred}");
            }
        }
    }
}

/// REQ-ING-010a, CR 601.2c, 303.4a. Every other permanent type gets a permanent of that type,
/// for a spell and for an Aura.
#[test]
fn req_ing_010a_smoke_supplies_other_permanent_types() {
    for kind in ["Artifact", "Battle", "Enchantment", "Land", "Luminary"] {
        let destroy = json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":0}});
        let d = targeting(zoned("BATTLEFIELD", has_type(kind)), destroy);
        assert_eq!(smoke::run(&d), Ok(()), "{kind}");
        let mut aura = card();
        let f = &mut aura.faces[0];
        f.card_types = vec!["Enchantment".into()];
        f.subtypes = vec!["Aura".into()];
        f.power = None;
        f.toughness = None;
        f.abilities = vec![
            serde_json::from_value(
                json!({"kind":"KEYWORD","abilityId":"on","keyword":"ENCHANT",
                "params":{"object":zoned("BATTLEFIELD", has_type(kind))}}),
            )
            .unwrap(),
        ];
        assert_eq!(smoke::run(&aura.seal().unwrap()), Ok(()), "Aura on {kind}");
    }
    // Two types at once need one permanent with both.
    let both = json!({"op":"AND","conditions":[has_type("Artifact"),{"pred":"IS_CREATURE"}]});
    let destroy = json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":0}});
    let d = targeting(zoned("BATTLEFIELD", both), destroy);
    assert_eq!(smoke::run(&d), Ok(()));
}

/// REQ-ING-010a, CR 601.2c, 305.9. What no helper can satisfy is still rejected: a land is never
/// a spell, and no creature can satisfy contradictory thresholds.
#[test]
fn req_ing_010a_smoke_rejects_unsupported_targets() {
    let counter = json!({"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0}});
    let large = json!({"op":"AND","conditions":[
        has_type("Creature"),{"pred":"POWER","cmp":"GE","value":{"LITERAL":9}}]});
    for (zone, op) in [("STACK", "COUNTER_SPELL"), ("BATTLEFIELD", "DESTROY")] {
        let positive = json!({"op":"AND","conditions":[large,{"pred":"HAS_COLOR","value":{"name":"blue"}},
            {"pred":"MANA_VALUE","cmp":"GE","value":{"LITERAL":4}}]});
        assert_eq!(
            smoke::run(&targeting(
                zoned(zone, positive),
                json!({"op":op,"objects":{"ref":"TARGET","slot":0}})
            )),
            Ok(())
        );
    }
    let large =
        json!({"op":"AND","conditions":[large,{"pred":"POWER","cmp":"LT","value":{"LITERAL":9}}]});
    for selector in [
        zoned("STACK", json!({"pred":"IS_LAND"})),
        zoned("STACK", has_type("Land")),
        zoned("STACK", large.clone()),
        zoned("BATTLEFIELD", large),
        zoned("BATTLEFIELD", has_type("Unknown")),
        zoned(
            "BATTLEFIELD",
            json!({"op":"NOT","condition":{"pred":"IS_CREATURE"}}),
        ),
    ] {
        let result = smoke::run(&targeting(selector.clone(), counter.clone()));
        assert!(
            result.as_ref().is_err_and(|e| e.contains("target")),
            "{selector}: {result:?}"
        );
    }
}

/// REQ-ING-010a, REQ-CAST-001; CR 601.2b, 601.2c, 608.2b. The registration smoke test announces
/// X = 1, and X = 0 if that has no legal target, and the greatest X that no cost has. The helper has power 1 and mana value 0.
#[test]
fn req_ing_010a_smoke_announces_x_for_targets() {
    let compare = |what: &str, cmp: &str| {
        zoned(
            "BATTLEFIELD",
            json!({"op":"AND","conditions":[
                {"pred":"IS_CREATURE"},{"pred":what,"cmp":cmp,"value":"X"}]}),
        )
    };
    let destroy = json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":0}});
    for (selector, cost, ok) in [
        (compare("POWER", "LE"), "{X}{G}", true),
        (compare("POWER", "EQ"), "{X}{G}", true),
        (compare("MANA_VALUE", "EQ"), "{X}{G}", true),
        (compare("POWER", "LT"), "{X}{G}", false),
        // CR 107.3f. No cost limits the X that the controller chooses then.
        (compare("POWER", "LE"), "{1}{G}", true),
        (compare("POWER", "LT"), "{1}{G}", true),
    ] {
        let mut d = targeting(selector.clone(), destroy.clone());
        d.faces[0].mana_cost = fineprint_dsl::mana::ManaCostDSL::parse(cost).ok();
        let result = smoke::run(&d.seal().unwrap());
        assert_eq!(result.is_ok(), ok, "{selector} {cost}: {result:?}");
    }
}

/// REQ-ING-010, REQ-DSL-006; CR 603.2. A trigger whose subject no event can match makes a client
/// definition UNSUPPORTED, with the fault, and an override with it is refused.
#[test]
fn unmatchable_event_subjects_are_reported() {
    let base = card();
    for (kind, subject, supported) in [
        ("LIFE_LOST", json!({"ref":"CONTROLLER"}), true),
        ("LIFE_GAINED", json!({"ref":"EACH_OPPONENT"}), true),
        ("LIFE_LOST", json!({"ref":"SELF"}), true),
        ("LIFE_GAINED", json!({"ref":"SELF"}), false),
        ("LIFE_LOST", json!({"ref":"THAT_PLAYER"}), false),
        ("ENTERS", json!({"ref":"CONTROLLER"}), false),
    ] {
        let mut d = base.clone();
        d.faces[0].abilities = vec![
            serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":"watch",
                "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":subject}},
                "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                    "amount":{"LITERAL":1}}]}))
            .unwrap(),
        ];
        let d = d.seal().unwrap();
        let e = engine(&d);
        let status = e.card_definition(&d.card_def_id).unwrap().support_status;
        assert_eq!(
            status != SupportStatus::Unsupported,
            supported,
            "{kind} {subject}"
        );
        let faults = e.get_card_support_report()[0].faults.concat();
        assert_eq!(faults.contains(kind), !supported, "{faults}");

        let mut e = engine(&base);
        let mut change = submission(&base);
        change.change = Change::Definition(Box::new(d));
        let report = e.register_card_overrides(vec![change]);
        assert_eq!(report.rejected.is_empty(), supported, "{report:?}");
        if !supported {
            assert!(report.rejected[0].reason.contains(kind), "{report:?}");
            assert_eq!(e.card_definition(&base.card_def_id), Some(&base));
        }
    }
}

/// REQ-ING-010a, REQ-FMT-004. Resolution can name a sealed definition
/// supplied later in the same batch. Bad dependencies never become fixtures.
#[test]
fn req_ing_010a_digital_registration_dependencies() {
    let conjure = |id: &str, target: &str| {
        let mut spell = CardDefinitionDSL::from_json(include_bytes!(
            "../../../../tests/fixtures/cards/layouts/digital_draft.json"
        ))
        .unwrap();
        spell.card_def_id = id.into();
        spell.faces[0].abilities = vec![
            serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"repeat",
                "effect":[{"op":"REPEAT","times":{"LITERAL":2},"body":[
                    {"op":"NATIVE_EFFECT","id":"native.digital","version":1,
                        "params":{"kind":"CONJURE","zone":"HAND","definition":target}}]}]
            }))
            .unwrap(),
        ];
        spell.seal().unwrap()
    };
    let candidate = card();
    let id = &candidate.card_def_id;
    let a = conjure("a", "b");
    let b = conjure("b", id);
    for defs in [
        vec![a.clone(), b.clone(), candidate.clone()],
        vec![candidate.clone(), b.clone(), a.clone()],
    ] {
        let ids = defs
            .iter()
            .map(|d| d.card_def_id.clone())
            .collect::<Vec<_>>();
        let mut e = RulesEngine::new();
        let report = e.register_card_definitions(defs);
        assert!(report.rejected.is_empty());
        assert_eq!(report.accepted, ids);
        assert_eq!(e.card_definition("a"), Some(&a));
        assert_eq!(e.card_definition("b"), Some(&b));
    }
    // A registered but partial definition is not an available digital card.
    let mut partial = candidate.clone();
    partial.faces[0].abilities.clear();
    partial.support_status = SupportStatus::Partial;
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![a.clone(), b.clone(), partial.seal().unwrap()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    assert_eq!(
        e.card_definition(id).unwrap().support_status,
        SupportStatus::Partial
    );
    for id in ["a", "b"] {
        assert_eq!(
            e.card_definition(id).unwrap().support_status,
            SupportStatus::Unsupported
        );
    }
    let mut stale = candidate.clone();
    stale.definition_hash.clear();
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(vec![b, stale]);
    assert_eq!(report.rejected.len(), 1);
    assert_eq!(
        e.card_definition("b").unwrap().support_status,
        SupportStatus::Unsupported
    );
    assert!(e.card_definition(id).is_none());
    let mut e = RulesEngine::new();
    e.register_card_definitions(vec![a, conjure("b", "a")]);
    for id in ["a", "b"] {
        assert_eq!(
            e.card_definition(id).unwrap().support_status,
            SupportStatus::Unsupported
        );
    }
    let myself = conjure("myself", "myself");
    assert!(smoke::digital_dependencies(&myself).unwrap().is_empty());
    assert!(smoke::run(&myself).is_ok());
}

/// REQ-ING-010. CR 704.3, 704.4, 704.5g. Resolve all the instructions
/// before checking lethal damage, including a replacement created last.
#[test]
fn req_ing_010_exile_on_lethal_damage_is_checked_by_the_live_host() {
    for (redirect, expected) in [(true, "exile"), (false, "graveyard")] {
        let mut spell = targeting(
            zoned("BATTLEFIELD", json!({"pred":"IS_CREATURE"})),
            json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
                "recipients":{"ref":"TARGET","slot":0},"amount":{"LITERAL":2}}),
        );
        if redirect {
            let AbilityAST::Spell(a) = &mut spell.faces[0].abilities[0] else {
                unreachable!()
            };
            a.effect.push(
                serde_json::from_value(json!({
                    "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"EXILE_IF_DIES",
                        "objects":{"ref":"TARGET","slot":0}}]
                }))
                .unwrap(),
            );
        }
        spell.card_def_id = "test.lethal".into();
        let spell = spell.seal().unwrap();
        let creature = card();
        let mut e = engine(&spell);
        let report = e.register_card_definitions(vec![creature.clone()]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let subject = e.card_definition(&spell.card_def_id).unwrap();
        let other = e.card_definition(&creature.card_def_id).unwrap();
        let mut s: serde_json::Value = serde_json::from_slice(&scenario(subject, 0)).unwrap();
        s["cardDatabase"]["definitionHashes"][&other.card_def_id] = json!(other.definition_hash);
        s["stack"] = s["battlefield"].take();
        s["battlefield"] = json!([{"id":"recipient","owner":"p2","card":other.card_def_id}]);
        s["script"] =
            json!([{"answer":{"type":"PASS_PRIORITY"}},{"answer":{"type":"PASS_PRIORITY"}}]);
        s["assertions"] =
            json!([{"kind":"zone","owner":"p2","zone":expected,"contents":["recipient"]}]);
        let mut c = submission(subject);
        c.tests = vec![serde_json::to_vec(&s).unwrap()];
        let r = e.register_card_overrides(vec![c]);
        assert_eq!(r.coverage.verified, 1, "{:?}", e.get_card_support_report());
    }
}

/// REQ-ING-016, REQ-ING-008. The report and the deck check name the unread line as printed.
#[test]
fn unread_line_is_named() {
    let mut d = card();
    d.support_status = SupportStatus::Partial;
    d.known_gaps = Some(vec!["f0a0: unread".into()]);
    d.faces[0].abilities.clear();
    d.faces[0].text = serde_json::from_value(json!([
        {"id":"t1","kind":"NAME_REF","ref":"SELF"},
        {"id":"t2","kind":"LITERAL","text":" enters twice."},
        {"id":"t3","kind":"LITERAL","text":"{T}: Do something new."}
    ]))
    .unwrap();
    let name = d.faces[0].name.clone();
    let d = d.seal().unwrap();
    let e = engine(&d);
    let entry = e.card_support(&d.card_def_id).unwrap();
    assert_eq!(json!([entry]), json!(e.get_card_support_report()));
    let [residue] = entry.residue.as_slice() else {
        panic!("{entry:?}")
    };
    assert_eq!((residue.line, residue.text_span), (0, (0, 2)));
    let first = format!("{name} enters twice.");
    assert_eq!(residue.text, format!("{first}\n{{T}}: Do something new."));
    assert!(e.card_support("absent").is_none());

    let mut f = preset("open-duel").unwrap();
    f.banlist_ref = None;
    f.deck.min_main = 1;
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: vec![DeckEntry {
            card_def_id: d.card_def_id.clone(),
            count: 1,
        }],
        sideboard: vec![],
    };
    let casual = e.validate_deck(&deck, &f);
    assert!(casual.valid, "{casual:?}");
    assert!(casual.warnings[0].message.contains(&first), "{casual:?}");
    f.card_policy = CardPolicy::tournament();
    let strict = e.validate_deck(&deck, &f);
    assert!(!strict.valid);
    assert!(strict.errors.iter().any(|i| i.message.contains(&first)));
}
