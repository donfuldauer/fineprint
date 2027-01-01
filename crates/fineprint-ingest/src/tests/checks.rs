// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;
use std::fs;

// REQ-ING-010(a). Exercise every synthetic definition with the public .pzl runner.
#[test]
fn entire_synthetic_library() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/cards");
    let mut catalog = BTreeMap::new();
    let mut failures = vec![];
    for dir in fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|d| d.path().is_dir())
    {
        for file in fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        {
            let d = CardDefinitionDSL::from_json(&fs::read(file.path()).unwrap()).unwrap();
            assert!(catalog.insert(d.card_def_id.clone(), d).is_none());
        }
    }
    assert!(catalog.len() >= 43);
    for d in catalog.values() {
        match run_with_catalog(d, &catalog) {
            Ok(bytes) => assert_eq!(bytes, generate(d, &catalog).unwrap()),
            Err(e) => failures.push(format!("{}: {e}", d.card_def_id)),
        }
    }
    failures.sort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn vanilla() -> CardDefinitionDSL {
    CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"
    ))
    .unwrap()
}

// REQ-ING-010(a). Cast or play each ordinary layout, and place each auxiliary layout.
#[test]
fn layout_matrix() {
    use fineprint_dsl::card::{FaceKind as F, LayoutBehavior as L};
    for layout in [
        L::Normal,
        L::Split,
        L::Room,
        L::Flip,
        L::Leveler,
        L::DfcNonmodal,
        L::DfcModal,
        L::Meld,
        L::Saga,
        L::Adventurer,
        L::Class,
        L::Prototype,
        L::Case,
        L::Omen,
        L::Station,
        L::Preparation,
        L::Mutate,
        L::Token,
        L::DfcToken,
        L::Venue,
        L::Planar,
        L::Scheme,
        L::Persona,
        L::Intrigue,
        L::Dungeon,
    ] {
        let mut d = vanilla();
        d.layout = layout;
        let alt = match layout {
            L::Split | L::Room => {
                d.faces[0].face_kind = F::LeftHalf;
                d.faces[0].card_types = vec![
                    if layout == L::Split {
                        "Sorcery"
                    } else {
                        "Enchantment"
                    }
                    .into(),
                ];
                d.faces[0].power = None;
                d.faces[0].toughness = None;
                Some(F::RightHalf)
            }
            L::Flip => Some(F::Flipped),
            L::DfcModal | L::DfcNonmodal | L::DfcToken => Some(F::Back),
            L::Venue | L::Planar | L::Scheme | L::Persona | L::Intrigue | L::Dungeon => {
                d.faces[0].power = None;
                d.faces[0].toughness = None;
                d.faces[0].card_types = vec![
                    match layout {
                        L::Venue => "Artifact",
                        L::Planar => "Plane",
                        L::Scheme => "Scheme",
                        L::Persona => "Persona",
                        L::Intrigue => "Intrigue",
                        _ => "Dungeon",
                    }
                    .into(),
                ];
                None
            }
            L::Adventurer => Some(F::Adventure),
            L::Prototype => Some(F::Prototype),
            L::Omen => Some(F::Omen),
            L::Preparation => Some(F::PrepareSpell),
            _ => None,
        };
        if let Some(kind) = alt {
            let mut other = d.faces[0].clone();
            other.face_kind = kind;
            d.faces.push(other);
        }
        let d = d.seal().unwrap();
        run_smoke(&d).unwrap_or_else(|e| panic!("{layout:?}: {e}"));
    }
}

// REQ-ING-010(a), REQ-CAST-001; CR 601.2c. The helper permanent is one the caster can target, and
// what the spell does to it leaves the expected zones right.
#[test]
fn targeted_spells() {
    let creature = json!({"pred":"IS_CREATURE"});
    let named = |name: &str| json!({"pred":"HAS_CARD_TYPE","value":{"name":name}});
    let whose = |pred: &str, who: Value| json!({"pred":pred,"player":who});
    let all =
        |conditions: Value| json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":conditions});
    let you = |pred: &str| whose(pred, json!({"ref":"CONTROLLER"}));
    // The target, and the owner and the controller of the helper.
    for (selector, owner, controller) in [
        (all(json!([creature, you("CONTROLLED_BY")])), "p2", "p1"),
        (all(json!([named("Creature"), you("OWNED_BY")])), "p1", "p1"),
        (
            all(json!([named("Artifact"), you("CONTROLLED_BY")])),
            "p2",
            "p1",
        ),
        (
            all(json!([
                creature,
                whose("CONTROLLED_BY", json!({"ref":"EACH_OPPONENT"}))
            ])),
            "p2",
            "p2",
        ),
        (all(json!([named("Artifact")])), "p2", "p2"),
        (all(json!([creature,{"pred":"TAPPED"}])), "p2", "p2"),
        (
            all(json!([creature,{"pred":"HAS_COUNTER","kind":"+1/+1"},you("CONTROLLED_BY")])),
            "p2",
            "p1",
        ),
        (
            all(json!([creature,{"pred":"HAS_COUNTER","kind":"-1/-1"}])),
            "p2",
            "p2",
        ),
        (all(json!([creature,{"pred":"ATTACKING"}])), "p2", "p1"),
        (all(json!([creature,{"pred":"BLOCKING"}])), "p2", "p2"),
        (
            all(json!([creature,{"pred":"HAS_KEYWORD","keyword":"FLYING"}])),
            "p2",
            "p2",
        ),
        (all(json!([{"pred":"IS_PERMANENT"}])), "p2", "p2"),
        (
            all(json!([{"op":"OR","conditions":[named("Artifact"), named("Enchantment")]}])),
            "p2",
            "p2",
        ),
    ] {
        for effect in [
            json!({"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}),
            json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"TARGET","slot":0}}),
        ] {
            for ty in ["Instant", "Sorcery"] {
                let mut d = vanilla();
                let f = &mut d.faces[0];
                f.card_types = vec![ty.into()];
                f.subtypes.clear();
                f.power = None;
                f.toughness = None;
                f.abilities = vec![
                    serde_json::from_value(json!({"kind":"SPELL","abilityId":"run",
                        "targets":[{"slot":0,"min":1,"max":1,"selector":selector}],
                        "effect":[effect]}))
                    .unwrap(),
                ];
                let d = d.seal().unwrap();
                let bytes =
                    run_smoke(&d).unwrap_or_else(|e| panic!("{selector} {effect} {ty}: {e}"));
                let doc: Value = serde_json::from_slice(&bytes).unwrap();
                let helper = &doc["battlefield"][0];
                if let Some(kind) = selector["conditions"][1]["kind"].as_str() {
                    assert_eq!(helper["counters"][kind], 1);
                }
                assert_eq!(helper["owner"], owner, "{selector}");
                let seat = helper.get("controller").unwrap_or(&helper["owner"]);
                assert_eq!(seat, controller, "{selector}");
            }
        }
    }
}

// REQ-ING-010(a). A broken pin, modified play or invalid availability must fail.
#[test]
fn rejects_invalid_subjects() {
    let mut d = vanilla();
    let mut doc: Value = serde_json::from_slice(&smoke(&d).unwrap()).unwrap();
    let mut host = StateHost::new();
    host.add_card(d.clone()).unwrap();
    doc["script"][0]["answer"]["type"] = json!("PLAY_LAND");
    let s = parse_scenario(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert!(!run_scenario(&s, &mut host).passed);
    d.definition_hash.clear();
    assert!(smoke(&d).is_err());
    let f = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/keywords/flier_2_2.json"
    ))
    .unwrap();
    let mut d = f.clone();
    let AbilityAST::Keyword(a) = &mut d.faces[0].abilities[0] else {
        panic!()
    };
    a.base.functions_in = Some(vec![fineprint_dsl::expr::Zone::OutsideGame]);
    assert!(
        smoke(&d.seal().unwrap())
            .unwrap_err()
            .contains("functionsIn")
    );
}

// REQ-ING-010(c). Client suggestions preserve the source and omit non-observable prose.
#[test]
fn observable_rulings() {
    let item = |comment: &str| Ruling {
        published_at: "2025-01-01".into(),
        source: "sample".into(),
        comment: comment.into(),
    };
    let input = BTreeMap::from([
        (
            "b".into(),
            vec![item("It enters the battlefield with counters.")],
        ),
        (
            "a".into(),
            vec![
                item("A historic note."),
                item("It deals damage equal to its power."),
            ],
        ),
    ]);
    let result = triage(&input);
    assert_eq!(result.as_array().unwrap().len(), 2);
    assert_eq!(result[0]["sourceId"], "a");
    assert_eq!(result[0]["assertions"], json!(["characteristics", "life"]));
    assert_eq!(
        result[1]["assertions"],
        json!(["zone", "counters", "events"])
    );
    assert_eq!(result[1]["comment"], input["b"][0].comment);
}

// REQ-ING-010(a,b). Even a passing generated scenario cannot earn VERIFIED.
#[test]
fn smoke_is_not_behavioral_evidence() {
    use fineprint_core::{
        api::{IRulesEngine, RulesEngine},
        support::{CardOverride, Change},
    };
    let d = vanilla();
    let subject = d.card_def_id.clone();
    let mut engine = RulesEngine::new();
    assert!(
        engine
            .register_card_definitions(vec![d.clone()])
            .rejected
            .is_empty()
    );
    let report = engine.register_card_overrides(vec![CardOverride {
        source_id: subject.clone(),
        rules_text_hash: d.source.rules_text_hash.clone(),
        override_source: None,
        change: Change::TestsOnly,
        tests: vec![run_smoke(&d).unwrap()],
    }]);
    assert_eq!(report.coverage.verified, 0);
    assert!(engine.get_card_support_report().iter().any(
        |r| r.card_def_id == subject && r.faults.iter().any(|f| f.contains("generated smoke"))
    ));
}

// REQ-ING-010(a). Missing and stale spellbook cards cannot pass via the catalog.
#[test]
fn draft_checks_real_dependency_seals() {
    let draft = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/layouts/digital_draft.json"
    ))
    .unwrap();
    let mut candidate = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/creatures/leader_2_2.json"
    ))
    .unwrap();
    assert!(
        run_smoke(&draft)
            .unwrap_err()
            .contains("missing draft dependency")
    );
    let key = candidate.card_def_id.clone();
    let bytes =
        run_with_catalog(&draft, &BTreeMap::from([(key.clone(), candidate.clone())])).unwrap();
    let parsed = parse_scenario(&bytes).unwrap();
    assert_eq!(
        parsed.setup.card_database.definition_hashes[&key],
        candidate.definition_hash
    );
    candidate.definition_hash.clear();
    assert!(run_with_catalog(&draft, &BTreeMap::from([(key, candidate)])).is_err());
}

// REQ-ING-010(a). The test oracle distinguishes resolving, entering, and surviving entry.
#[test]
fn req_ing_010_entry_outcomes() {
    let run = |d: CardDefinitionDSL| -> Value {
        let d = d.seal().unwrap();
        let bytes = run_smoke(&d).unwrap();
        assert_eq!(bytes, run_smoke(&d).unwrap());
        serde_json::from_slice(&bytes).unwrap()
    };
    let mut d = vanilla();
    d.faces[0].abilities = vec![
        serde_json::from_value(json!({
            "kind":"KEYWORD","abilityId":"choose","keyword":"RIOT"
        }))
        .unwrap(),
    ];
    let doc = run(d.clone());
    assert_eq!(
        doc["assertions"][3]["expect"]["abilities"],
        json!(["HASTE", "RIOT"])
    );
    d.faces[0].abilities = vec![serde_json::from_value(json!({
        "kind":"STATIC","abilityId":"grant","effects":[{"type":"CHAR","layer":"6",
        "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
        "modification":{"op":"ADD_ABILITY","ability":{"kind":"KEYWORD","abilityId":"flight","keyword":"FLYING"}}}]
    })).unwrap()];
    assert_eq!(
        run(d.clone())["assertions"][3]["expect"]["abilities"],
        json!(["FLYING", "STATIC"])
    );
    d.faces[0].abilities.clear();
    d.faces[0].toughness = Some(fineprint_dsl::card::ValueExpressionAST::Literal(0));
    let doc = run(d.clone());
    assert_eq!(doc["assertions"][0]["zone"], "graveyard");
    let events = &doc["assertions"][2]["events"];
    assert_eq!(events[1]["fields"]["to"], "BATTLEFIELD");
    assert_eq!(events[2]["fields"]["to"], "GRAVEYARD");
    d.faces[0].abilities = vec![
        serde_json::from_value(json!({
            "kind":"KEYWORD","abilityId":"grow","keyword":"MODULAR","params":{"n":2}
        }))
        .unwrap(),
    ];
    assert_eq!(run(d)["assertions"][0]["zone"], "battlefield");
}

// REQ-ING-010(a). Placement observes rules without running the combat phase.
#[test]
fn req_ing_010_token_with_rule() {
    let mut d = vanilla();
    d.layout = fineprint_dsl::card::LayoutBehavior::Token;
    d.faces[0].abilities = vec![
        serde_json::from_value(json!({
            "kind":"STATIC","abilityId":"rule","effects":[{"type":"RULE",
            "kind":"BLOCK_RESTRICTION","blockers":{"ref":"SELF"},"rule":"CANT_BLOCK"}]
        }))
        .unwrap(),
    ];
    let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
    assert_eq!(
        doc["assertions"][2]["expect"]["abilities"],
        json!(["STATIC"])
    );
}

// REQ-ING-010(a). Exile is the final zone after the prepaid cast from the hand.
#[test]
fn req_ing_010_exiling_spell() {
    for keyword in ["REBOUND", "PARADIGM"] {
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Sorcery".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        f.abilities = vec![
            serde_json::from_value(json!({
                "kind":"KEYWORD","abilityId":"after","keyword":keyword
            }))
            .unwrap(),
        ];
        let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
        assert_eq!(doc["assertions"][0]["zone"], "exile");
        assert_eq!(doc["assertions"][2]["events"][1]["fields"]["to"], "EXILE");
    }
}

// REQ-ING-010(a). Every modal branch requires a different permanent type.
#[test]
fn req_ing_010_required_modal_target() {
    let mut d = vanilla();
    let f = &mut d.faces[0];
    f.card_types = vec!["Sorcery".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    let modes = ["Creature", "Artifact"].map(|kind| {
        json!({
            "id":kind,"targets":[{"slot":0,"min":1,"max":1,"selector":{
                "zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":kind}
            }}],"effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]
        })
    });
    f.abilities =
        vec![serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"choose","effect":[],"modes":{"min":1,"max":1,"modes":modes}
    })).unwrap()];
    let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
    assert_eq!(doc["battlefield"][0]["id"], "target");
}

// REQ-ING-010(a). Aura helpers reflect the requested type, quality and controller.
#[test]
fn req_ing_010_aura_restrictions() {
    for (object, controller) in [
        (
            json!({"pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}}),
            "p1",
        ),
        (
            json!({"pred":"HAS_CARD_TYPE","value":{"name":"Battle"}}),
            "p1",
        ),
        (
            json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]}),
            "p2",
        ),
        (
            json!({"pred":"HAS_SUBTYPE","value":{"name":"Forest"}}),
            "p1",
        ),
        (
            json!({"op":"AND","conditions":[{"pred":"IS_LAND"},{"pred":"HAS_SUPERTYPE","value":{"name":"Basic"}}]}),
            "p1",
        ),
    ] {
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Enchantment".into()];
        f.subtypes = vec!["Aura".into()];
        f.power = None;
        f.toughness = None;
        f.abilities =
            vec![serde_json::from_value(json!({
            "kind":"KEYWORD","abilityId":"attach","keyword":"ENCHANT","params":{"object":object}
        })).unwrap()];
        let bytes = run_smoke(&d.seal().unwrap()).unwrap_or_else(|e| panic!("{object}: {e}"));
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        let helper = &doc["battlefield"][0];
        for (card_type, counter) in [("Luminary", "loyalty"), ("Battle", "defense")] {
            if object["value"]["name"] == card_type {
                assert_eq!(helper["counters"][counter], 3);
                if card_type == "Battle" {
                    assert_eq!(doc["script"][0]["answer"]["protectors"]["target"], "p1");
                }
            }
        }
        assert_eq!(
            helper.get("controller").unwrap_or(&helper["owner"]),
            controller
        );
    }
}

/// REQ-FMT-004, REQ-ING-010a. CR 614.12. A permanent can make a card as it enters.
#[test]
fn cards_made_on_entry_are_in_the_scenario() {
    use fineprint_core::api::{IRulesEngine, RulesEngine};
    let other = vanilla();
    let catalog = BTreeMap::from([(other.card_def_id.clone(), other.clone())]);
    for kind in ["Land", "Artifact"] {
        let mut subject = CardDefinitionDSL::from_json(include_bytes!(
            "../../../../tests/fixtures/cards/layouts/digital_draft.json"
        ))
        .unwrap();
        let face = &mut subject.faces[0];
        face.card_types = vec![kind.into()];
        if kind == "Land" {
            face.mana_cost = None;
        }
        face.abilities = vec![
            serde_json::from_value(json!({
                "kind":"REPLACEMENT","abilityId":"enters",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"INSTEAD","instructions":[
                    {"op":"FOLLOW_MOVE","bind":"$d","body":[
                        {"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":{
                            "kind":"DRAFT","spellbook":"book","pool":[other.card_def_id]}},
                        {"op":"MOVE","objects":{"ref":"BOUND","var":"$d"},"toZone":"EXILE",
                            "faceDown":true}]}]}]
            }))
            .unwrap(),
        ];
        let subject = subject.seal().unwrap();
        run_with_catalog(&subject, &catalog).unwrap();
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(vec![subject.clone(), other.clone()]);
        assert!(report.rejected.is_empty(), "{report:?}");
        let status = engine.card_definition(&subject.card_def_id).unwrap();
        assert_eq!(status.support_status, subject.support_status, "{kind}");
    }
}

/// REQ-FMT-004, REQ-ING-010a. Dependencies are pinned even in repeated and
/// optional actions, with no extra copies of the subject used as substitutes.
#[test]
fn conjure_pins_external_definitions() {
    let mut subject = CardDefinitionDSL::from_json(include_bytes!(
        "../../../../tests/fixtures/cards/layouts/digital_draft.json"
    ))
    .unwrap();
    let other = vanilla();
    subject.faces[0].abilities =
        vec![serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"pair","effect":[{"op":"REPEAT",
        "times":{"LITERAL":2},"body":[{"op":"NATIVE_EFFECT","id":"native.digital","version":1,
        "params":{"kind":"CONJURE","definition":other.card_def_id,"zone":"HAND"}}]}]
    })).unwrap()];
    let subject = subject.seal().unwrap();
    assert!(run_smoke(&subject).is_err());
    let catalog = BTreeMap::from([(other.card_def_id.clone(), other.clone())]);
    let bytes = run_with_catalog(&subject, &catalog).unwrap();
    let pins = parse_scenario(&bytes)
        .unwrap()
        .setup
        .card_database
        .definition_hashes;
    assert_eq!(pins[&other.card_def_id], other.definition_hash);
    assert_eq!(pins.len(), 2);
}

/// REQ-ING-010a. Legality of a required permanent target is checked
/// against a real counter, Aura or Equipment on the generated battlefield.
#[test]
fn req_ing_010_attachment_target_fixtures() {
    for kind in ["EQUIPPED", "ENCHANTED", "MODIFIED"] {
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Instant".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        f.abilities =
            vec![serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"tap",
            "targets":[{"slot":0,"min":1,"max":1,"selector":{
             "zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"IS_CREATURE"},{"pred":"HAS_DESIGNATION","kind":kind}]}}],
            "effect":[{"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"TARGET","slot":0}}]
        })).unwrap()];
        let bytes = run_smoke(&d.seal().unwrap()).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        if kind == "MODIFIED" {
            assert_eq!(doc["battlefield"][0]["counters"]["charge"], 1);
        } else {
            assert_eq!(doc["battlefield"][1]["attachedTo"], "target");
        }
    }
}

// REQ-ING-010(a), CR 725.1b, 725.2b. Exile is visible in both the final
// state and the event sequence for a spell that ends the turn or combat.
#[test]
fn req_ing_010_end_turn_clears_stack() {
    for native in ["native.turn.end_turn", "native.turn.end_combat"] {
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Instant".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        f.abilities = vec![
            serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"end","effect":[{"op":"NATIVE_EFFECT",
                "id":native,"version":1,"params":{}}]
            }))
            .unwrap(),
        ];
        let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
        assert_eq!(
            doc["turn"]["phase"] == "COMBAT",
            native == "native.turn.end_combat"
        );
        assert_eq!(doc["assertions"][0]["zone"], "exile");
        assert_eq!(doc["assertions"][2]["events"][1]["fields"]["to"], "EXILE");
    }
}

/// REQ-ING-010, CR 614.6. A compulsory replacement active on
/// the stack changes both the final-zone assertion and the required event.
#[test]
fn req_ing_010_self_replacement_predicts_only_applicable_shuffles() {
    for (zones, expected, wire) in [
        (json!(["HAND", "STACK", "LIBRARY"]), "library", "LIBRARY"),
        (json!(["HAND", "LIBRARY"]), "graveyard", "GRAVEYARD"),
    ] {
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Instant".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        f.abilities=serde_json::from_value(json!([
            {"kind":"SPELL","abilityId":"life","effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]},
            {"kind":"REPLACEMENT","abilityId":"return","functionsIn":zones,
             "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
             "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"LIBRARY","revealAndShuffle":true}}]}
        ])).unwrap();
        let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
        assert_eq!(doc["assertions"][0]["zone"], expected);
        assert_eq!(doc["assertions"][0]["contents"], json!(["subject"]));
        let fields = &doc["assertions"][2]["events"][1]["fields"];
        assert_eq!(fields["from"], "STACK");
        assert_eq!(fields["to"], wire);
    }
}

#[test]
fn req_ing_010_shuffled_spell_leaves_the_stack_for_library() {
    let mut d = vanilla();
    let f = &mut d.faces[0];
    f.card_types = vec!["Sorcery".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"shuffle-self","effect":[
                {"op":"MOVE","objects":{"ref":"SELF"},"toZone":"LIBRARY","position":"TOP"},
                {"op":"SHUFFLE","player":{"ref":"OWNER_OF","of":{"ref":"SELF"}}}]
        }))
        .unwrap(),
    ];
    let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
    assert_eq!(doc["assertions"][0]["zone"], "library");
    assert_eq!(doc["assertions"][0]["order"], "includes");
    assert_eq!(doc["assertions"][0]["contents"], json!(["subject"]));
    assert_eq!(doc["assertions"][1]["zone"], "stack");
    let fields = &doc["assertions"][2]["events"][1]["fields"];
    assert_eq!(fields["object"], "subject");
    assert_eq!(fields["from"], "STACK");
    assert_eq!(fields["to"], "LIBRARY");
}

#[test]
fn req_ing_010_entry_keyword_counter_modes() {
    let mut d = vanilla();
    d.faces[0].abilities=serde_json::from_value(json!([{
        "kind":"REPLACEMENT","abilityId":"entry-choice",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[
          {"op":"CHOOSE","store":"entry.counterKinds","choice":{"kind":"MODE","chooser":{"ref":"CONTROLLER"},"candidates":{"ENUM":["reach","vigilance","lifelink"]},"min":{"LITERAL":2},"max":{"LITERAL":2}}},
          {"op":"MODIFY_EVENT","set":{"counterKindFrom":"entry.counterKinds","counterCount":1}}]
    }])).unwrap();
    let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
    assert_eq!(
        doc["assertions"][3]["expect"]["abilities"],
        json!(["REACH", "REPLACEMENT", "VIGILANCE"])
    );
}

#[test]
fn req_ing_010_discard_after_return_to_hand() {
    let mut d = vanilla();
    let f = &mut d.faces[0];
    f.card_types = vec!["Sorcery".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.abilities=serde_json::from_value(json!([{"kind":"SPELL","abilityId":"return-discard","effect":[
        {"op":"MOVE","objects":{"ref":"SELF"},"toZone":"HAND"},
        {"op":"DISCARD","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1},"choice":{"chooser":{"ref":"CONTROLLER"},"hidden":true,"kind":"OBJECTS","random":true}}
    ]}])).unwrap();
    let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
    assert_eq!(doc["assertions"][0]["zone"], "graveyard");
    assert_eq!(doc["assertions"][2]["events"][1]["fields"]["to"], "HAND");
    assert_eq!(doc["assertions"][2]["events"][2]["fields"]["from"], "HAND");
}

#[test]
fn req_ing_010_dynamic_hand_entry_and_fixed_coin_replay() {
    for key in ["game.handTotal", "opponent.largestHand"] {
        let mut d = vanilla();
        d.faces[0].abilities=serde_json::from_value(json!([{
            "kind":"STATIC","abilityId":"hand-value","effects":[{
                "affected":{"ref":"SELF"},"type":"CHAR","layer":"7a","isCDA":true,
                "modification":{"op":"SET_BASE_PT","power":{"MEMORY":key},"toughness":{"MEMORY":key}}
            }]
        }])).unwrap();
        let d = d.seal().unwrap();
        let doc: Value = serde_json::from_slice(&run_smoke(&d).unwrap()).unwrap();
        assert_eq!(doc["assertions"][0]["zone"], "graveyard");
        assert_eq!(
            doc["assertions"][2]["events"][2]["fields"]["from"],
            "BATTLEFIELD"
        );
    }
    for (win, destination) in [(1, "hand"), (0, "graveyard")] {
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Sorcery".to_owned()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        f.abilities=serde_json::from_value(json!([{
            "kind":"SPELL","abilityId":"coin-return","effect":[{
                "op":"RANDOM_TRIAL","action":"FLIP_COIN","player":{"ref":"CONTROLLER"},
                "body":[{"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"trial.result"},"rhs":{"LITERAL":win}},
                    "then":[{"op":"MOVE","objects":{"ref":"SELF"},"toZone":"HAND"}]}]
            }]
        }])).unwrap();
        let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
        assert_eq!(doc["assertions"][0]["zone"], destination);
    }
}

/// REQ-ING-010. Search remainders and fixtures for unselected
/// alternative costs can share the resolving spell's destination.
#[test]
fn req_ing_010_shared_destination_keeps_subject_assertion() {
    use crate::{grammar::Grammar, import::normalize::normalize_card, tokenize::TokenizerConfig};
    use fineprint_dsl::vocab::RulesVocabulary;
    let config = TokenizerConfig::default();
    let parser = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    for text in [
        "Search your library for two cards. Put one into your hand and the other into your graveyard. Then shuffle.",
        "Search your library for four cards and reveal them. Target opponent chooses one. Put that card into your hand and the rest into your graveyard. Then shuffle.",
        "Kicker {2}\nReturn target creature card from your graveyard to your hand. If Synthetic Courier was kicked, instead return two target creature cards from your graveyard to your hand.",
    ] {
        let data = normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000028","name":"Synthetic Courier",
            "layout":"normal","type_line":"Sorcery","mana_cost":"{3}","oracle_text":text,
            "keywords":if text.starts_with("Kicker"){json!(["Kicker"])}else{json!([])}
        }))
        .unwrap();
        let parsed = parser.parse(&data);
        assert!(parsed.fully_parsed(), "{text}: {:?}", parsed.abilities);
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Sorcery".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        f.abilities = parsed.abilities[0]
            .iter()
            .flat_map(|line| line.ast.iter().cloned())
            .collect();
        let doc: Value = serde_json::from_slice(&run_smoke(&d.seal().unwrap()).unwrap()).unwrap();
        let zone = &doc["assertions"][0];
        assert_eq!(zone["order"], "includes");
        assert_eq!(zone["contents"], json!(["subject"]));
        assert_eq!(zone["zone"], "graveyard");
        assert_eq!(
            doc["assertions"][2]["events"][1]["fields"]["to"],
            "GRAVEYARD"
        );
    }
}

/// REQ-ING-010(a). Exercise a token-only target in both registration
/// and replay. A nontoken target never inherits another helper's marker.
#[test]
fn req_ing_010_positive_and_negative_token_targets() {
    for token in [true, false] {
        let mut card = vanilla();
        let f = &mut card.faces[0];
        f.card_types = vec!["Sorcery".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        let constraint = if token {
            json!({"pred":"IS_TOKEN"})
        } else {
            json!({"op":"NOT","condition":{"pred":"IS_TOKEN"}})
        };
        f.abilities=vec![serde_json::from_value(json!({
            "abilityId":"copies","kind":"SPELL","effect":[{"op":"CREATE_COPY_TOKEN",
            "of":{"ref":"TARGET","slot":0},"count":{"LITERAL":2}}],
            "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],
                "op":"AND","conditions":[constraint,{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},
                {"pred":"IS_PERMANENT"}]}}]
        })).unwrap()];
        let doc: Value =
            serde_json::from_slice(&run_smoke(&card.seal().unwrap()).unwrap()).unwrap();
        assert_eq!(doc["script"][0]["answer"]["type"] == "SETUP", token);
        if token {
            assert_eq!(doc["script"][0]["answer"]["tokens"], json!(["target"]));
        }
    }
}

#[test]
fn req_ing_010_entry_timing_agrees_between_registration_and_scenario() {
    for fresh in [false, true] {
        let mut card = vanilla();
        let f = &mut card.faces[0];
        f.card_types = vec!["Instant".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        let mut restriction = json!({"pred":"ENTERED_THIS_TURN"});
        if !fresh {
            restriction = json!({"op":"NOT","condition":restriction});
        }
        f.abilities = vec![
            serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"destroy",
                "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],
                    "op":"AND","conditions":[{"pred":"IS_CREATURE"},restriction]}}],
                "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]
            }))
            .unwrap(),
        ];
        let doc: Value =
            serde_json::from_slice(&run_smoke(&card.seal().unwrap()).unwrap()).unwrap();
        let turn = doc["turn"]["number"].as_u64().unwrap();
        let entry = doc["battlefield"][0]["controlledSinceTurn"]
            .as_u64()
            .unwrap_or(0);
        assert_eq!(turn == entry, fresh);
    }
}

#[test]
fn req_ing_010_prior_damage_agrees_between_registration_and_scenario() {
    for role in [
        "RECEIVED",
        "DEALT",
        "DEALT_TO_CONTROLLER",
        "DEALT_TO_PLAYER",
        "DEALT_TO_OPPONENT",
    ] {
        let mut card = vanilla();
        let f = &mut card.faces[0];
        f.card_types = vec!["Instant".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        let restriction = json!({"pred":"DAMAGE_THIS_TURN","role":role,"combat":true});
        f.abilities = vec![
            serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"destroy",
                "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],
                    "op":"AND","conditions":[{"pred":"IS_CREATURE"},restriction]}}],
                "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]
            }))
            .unwrap(),
        ];
        let card = card.seal().unwrap();
        let plan = fineprint_core::support::smoke::plan(&card).unwrap();
        if role == "RECEIVED" {
            assert_eq!(
                plan.helpers()[0].definition.faces[0].toughness,
                Some(fineprint_dsl::expr::ValueExpressionAST::Literal(2))
            );
        }
        let bytes = run_smoke(&card).unwrap();
        assert_eq!(bytes, run_smoke(&card).unwrap());
    }
}

#[test]
fn req_ing_010_team_anthem_and_power_below_count() {
    let mut card = vanilla();
    for group in ["ALL_PLAYERS", "OTHER_PLAYERS", "TEAMMATES", "YOUR_TEAM"] {
        card.faces[0].abilities=vec![serde_json::from_value(json!({
            "kind":"STATIC","abilityId":"anthem","effects":[{"type":"CHAR","layer":"6",
                "affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                    {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"players":group}}]},
                "modification":{"op":"ADD_ABILITY","ability":{"kind":"KEYWORD","abilityId":"gift","keyword":"HASTE"}}
            }]
        })).unwrap()];
        run_smoke(&card.clone().seal().unwrap()).unwrap();
    }
    let f = &mut card.faces[0];
    f.card_types = vec!["Instant".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.abilities =
        vec![serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"tap","targets":[{"slot":0,"min":1,"max":1,
        "selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"IS_CREATURE"},{"pred":"POWER","cmp":"LT","value":{
                "COUNT":{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"},"zones":["GRAVEYARD"]}
            }}]}}],
        "effect":[{"op":"TAP_OR_UNTAP","objects":{"ref":"TARGET","slot":0},"action":"TAP"}]
    })).unwrap()];
    let def = card.seal().unwrap();
    let trial = fineprint_core::support::smoke::plan(&def).unwrap();
    assert_eq!(
        trial.helpers()[0].definition.faces[0].power,
        Some(fineprint_dsl::expr::ValueExpressionAST::Literal(-1))
    );
    run_smoke(&def).unwrap();
}

/// REQ-ING-010a. A land with intrinsic counters must survive its
/// first state-based action check, without resolving a spell.
#[test]
fn req_ing_010_land_entry_uses_intrinsic_counters() {
    for kind in ["Luminary", "Battle"] {
        let mut d = vanilla();
        let face = &mut d.faces[0];
        face.card_types = vec!["Land".into(), kind.into()];
        face.subtypes.clear();
        face.power = None;
        face.toughness = None;
        face.loyalty = (kind == "Luminary").then_some(1);
        face.defense = (kind == "Battle").then_some(3);
        let d = d.seal().unwrap();
        let bytes = run_smoke(&d).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("PLAY_LAND"));
        assert!(!text.contains("INITIATE_CAST"));
    }
}

/// REQ-ING-010. The target of an ability grant stays in the graveyard
/// alongside the resolved spell. Check the subject and both zone moves.
#[test]
fn req_ing_010_graveyard_grant_preserves_its_target() {
    let mut d = vanilla();
    let f = &mut d.faces[0];
    f.card_types = vec!["Instant".into()];
    f.subtypes.clear();
    f.power = None;
    f.toughness = None;
    f.abilities=vec![serde_json::from_value(json!({
        "kind":"SPELL","abilityId":"grant","targets":[{
            "slot":0,"min":1,"max":1,"selector":{"zones":["GRAVEYARD"],
            "op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
            {"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}}]}
        }],"effect":[{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"CHAR","affected":{"ref":"TARGET","slot":0},"layer":"6",
            "modification":{"op":"ADD_KEYWORD","keyword":"FLASHBACK","params":{"costFromMana":true}}}]}]
    })).unwrap()];
    let bytes = run_smoke(&d.seal().unwrap()).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["assertions"][0]["contents"], json!(["subject"]));
    assert_eq!(doc["assertions"][0]["order"], "includes");
    assert_eq!(
        doc["assertions"][2]["events"][1]["fields"]["to"],
        "GRAVEYARD"
    );
}

/// REQ-ING-010. A price in the effect that can't be paid leaves the targets
/// where they are, and a spell can exile a card and then itself.
#[test]
fn req_ing_010_targets_share_the_zone_of_the_resolved_spell() {
    let mine = json!([{"slot":0,"min":1,"max":1,"selector":{"zones":["GRAVEYARD"],
        "op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
        {"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}]}}]);
    let priced = json!([{"op":"UNLESS","mandatory":true,"payer":{"ref":"CONTROLLER"},
        "cost":[{"cost":"SACRIFICE","selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
            "count":{"LITERAL":1}}],
        "body":[],"ifPaid":[{"op":"MOVE","objects":{"ref":"TARGET","slot":0},"toZone":"BATTLEFIELD"}]}]);
    let exiling = json!([
        {"op":"MOVE","objects":{"ref":"TARGET","slot":0},"toZone":"EXILE"},
        {"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}]);
    let marking = json!([{"op":"FOLLOW_MOVE","bind":"$gone","body":[
        {"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"},
        {"op":"PUT_COUNTERS","objects":{"ref":"BOUND","var":"$gone"},"kind":"time",
            "count":{"LITERAL":3}}]}]);
    // Only the last one leaves the subject alone in its zone, which is the stricter assertion.
    for (effect, zone, order) in [
        (priced, "graveyard", json!("includes")),
        (exiling, "exile", json!("includes")),
        (marking, "exile", Value::Null),
    ] {
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Sorcery".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        f.abilities = serde_json::from_value(json!([
            {"kind":"SPELL","abilityId":"shared","targets":mine.clone(),"effect":effect}]))
        .unwrap();
        let bytes = run_smoke(&d.seal().unwrap()).unwrap();
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc["assertions"][0]["zone"], zone);
        assert_eq!(doc["assertions"][0]["order"], order);
        assert_eq!(doc["assertions"][0]["contents"], json!(["subject"]));
    }
}

/// REQ-ING-010a. The land play consumes the special action, but the
/// entry replacement can't take a partial payment on the empty board.
#[test]
fn req_ing_010_land_entry_unpaid_reaches_the_graveyard() {
    for (fee, n) in [("SACRIFICE", 1), ("SACRIFICE", 2), ("DISCARD", 1)] {
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Land".into()];
        f.subtypes.clear();
        f.power = None;
        f.toughness = None;
        f.abilities=vec![serde_json::from_value(json!({
           "kind":"REPLACEMENT","abilityId":"price","match":{"event":"ENTERS","affected":{"ref":"SELF"}},
           "replaceWith":[{"op":"MODIFY_EVENT","set":{"entryPayment":fee,"mayDecline":false,
           "paymentCount":n,"paymentFilter":{"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}}]
        })).unwrap()];
        let bytes = run_smoke(&d.seal().unwrap()).unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc["assertions"][0]["zone"], "graveyard");
        assert_eq!(
            doc["assertions"][2]["events"][0]["fields"]["to"],
            "GRAVEYARD"
        );
        assert_eq!(doc["script"][0]["answer"]["type"], "PLAY_LAND");
    }
}

/// A sorcery with these abilities.
fn sorcery(abilities: Value) -> CardDefinitionDSL {
    let mut d = vanilla();
    let f = &mut d.faces[0];
    f.card_types = vec!["Sorcery".into()];
    f.subtypes.clear();
    (f.power, f.toughness) = (None, None);
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}

/// The generated scenario of `d`, which its replay has passed.
fn replayed(d: &CardDefinitionDSL) -> Value {
    let bytes = run_smoke(d).unwrap_or_else(|e| panic!("{:?}: {e}", d.faces[0].abilities));
    serde_json::from_slice(&bytes).unwrap()
}

/// REQ-ING-010a. Where a spell ends follows from what the scenario settles: numbers that it
/// remembers, votes, the number of its casts and rules about the graveyard.
#[test]
fn req_ing_010_settled_destination_of_the_spell() {
    let me = json!({"ref":"CONTROLLER"});
    let own = |zone: &str| json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":zone});
    let is = |cmp: &str, key: &str, n: i64| json!({"pred":"COMPARE","cmp":cmp,"lhs":{"MEMORY":key},"rhs":{"LITERAL":n}});
    let spell = |effect: Value| json!({"kind":"SPELL","abilityId":"run","effect":effect});
    let vote = json!({"op":"VOTE","controllerFirst":true,"voters":{"players":"ALL_PLAYERS"},"store":"test.vote",
        "choice":{"chooser":me,"kind":"MODE","candidates":{"ENUM":["leave","stay"]}}});
    let ahead = |a: i64, b: i64| {
        json!({"pred":"COMPARE","cmp":"GT","lhs":{"MEMORY":format!("test.vote.count.{a}")},
            "rhs":{"MEMORY":format!("test.vote.count.{b}")}})
    };
    let gain = json!({"op":"GAIN_LIFE","player":me,"amount":{"LITERAL":1}});
    let note = |n: i64| json!({"op":"REMEMBER","key":"n","into":"MEMORY","value":{"LITERAL":n}});
    let found = |kind: &str| {
        json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},"lhs":{"COUNT":
            {"zones":["LIBRARY"],"pred":"HAS_CARD_TYPE","value":{"name":kind}}}},"then":[note(1)]})
    };
    let each = |body: Value| json!({"op":"FOR_EACH","iterator":{"players":"ALL_PLAYERS"},"bind":"$p","body":[body]});
    let last = json!({"op":"IF","cond":is("EQ", "n", 0),"then":[own("HAND")]});
    let rule = |who: Value| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"GRAVEYARD_TO_EXILE","players":who}]})
    };
    let discard = json!({"op":"MILL","player":me,"count":{"LITERAL":1}});
    let pick = json!({"op":"CHOOSE_FROM","bind":"$c","choice":{"chooser":me,"kind":"OBJECTS",
        "candidates":{"SELECTOR":{"zones":["GRAVEYARD"],"pred":"IS_CREATURE"}},
        "min":{"LITERAL":0},"max":{"LITERAL":1}},"body":[gain, own("EXILE")]});
    let name = &vanilla().faces[0].name;
    let again = |n: i64| {
        let cond = is("GE", &format!("controller.spellsCastThisGame.{name}"), n);
        json!({"op":"IF","cond":{"op":"AND","conditions":[is("EQ", "source.castFromHand", 1), cond]},
            "then":[gain],"else":[own("LIBRARY"), gain]})
    };
    let both = json!({"op":"MOVE","toZone":"LIBRARY","position":"TOP","objects":{"op":"OR",
        "zones":["STACK","GRAVEYARD"],"conditions":[{"pred":"SAME_AS","ref":"SELF"},
        {"pred":"IS_CREATURE"}]}});
    let shuffle = json!({"op":"SHUFFLE","player":me});
    for (abilities, zone) in [
        (
            json!([spell(
                json!([vote, {"op":"IF","cond":ahead(0, 1),"then":[own("EXILE")]}])
            )]),
            "exile",
        ),
        (
            json!([spell(
                json!([vote, {"op":"IF","cond":ahead(1, 0),"then":[own("EXILE")]}])
            )]),
            "graveyard",
        ),
        (
            json!([spell(json!([note(0), each(found("Creature")), last]))]),
            "hand",
        ),
        (json!([spell(json!([pick]))]), "exile"),
        (json!([spell(json!([again(2)]))]), "library"),
        (json!([spell(json!([both, shuffle]))]), "library"),
        (
            json!([spell(json!([gain])), {"kind":"SPELL","abilityId":"rule","effect":[rule(me.clone())]}]),
            "exile",
        ),
        (json!([spell(json!([rule(me.clone()), discard]))]), "exile"),
        (
            json!([spell(json!([rule(json!({"ref":"EACH_OPPONENT"}))]))]),
            "graveyard",
        ),
    ] {
        let doc = replayed(&sorcery(abilities.clone()));
        let end = &doc["assertions"][0];
        assert_eq!(end["zone"], zone, "{abilities}");
        assert_eq!(end["contents"], json!(["subject"]), "{abilities}");
        let to = &doc["assertions"][2]["events"][1]["fields"]["to"];
        assert_eq!(*to, zone.to_uppercase(), "{abilities}");
    }
    // The library holds a card of the spell's own type, so the number is no longer 0.
    let doc: Value = serde_json::from_slice(
        &smoke(&sorcery(json!([spell(json!([
            note(0),
            each(found("Sorcery")),
            last
        ]))])))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(doc["assertions"][0]["zone"], "graveyard");
}

/// REQ-ING-010a. Cards that the spell leaves where they are, or spells of the caster's that resolve
/// after it, share its graveyard. Nothing else loosens the assertion.
#[test]
fn req_ing_010_cards_that_stay_beside_the_spell() {
    let me = json!({"ref":"CONTROLLER"});
    let slot = |zone: &str, kind: &str, who: &str| {
        json!([{"slot":0,"min":1,"max":1,"selector":{"zones":[zone],"op":"AND","conditions":[
            {"pred":"HAS_CARD_TYPE","value":{"name":kind}},{"pred":who,"player":me}]}}])
    };
    let target = json!({"ref":"TARGET","slot":0});
    let copy = json!({"op":"COPY_SPELL_OR_ABILITY","objects":target,"newTargets":true});
    let declined = json!({"op":"MAY","player":me,"body":[
        {"op":"MOVE","objects":target,"toZone":"LIBRARY","position":"TOP"}]});
    let forever = json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,
        "params":{"kind":"PERPETUAL","objects":target,"power":1,"toughness":1}});
    let taken = json!({"op":"MOVE","objects":target,"toZone":"HAND"});
    let mine = slot("GRAVEYARD", "Creature", "OWNED_BY");
    let answered = slot("STACK", "Instant", "CONTROLLED_BY");
    for (targets, effect, order) in [
        (&answered, &copy, json!("includes")),
        (&mine, &declined, json!("includes")),
        (&mine, &forever, json!("includes")),
        (&mine, &taken, Value::Null),
    ] {
        let mut d = sorcery(
            json!([{"kind":"SPELL","abilityId":"run","targets":targets,"effect":[effect]}]),
        );
        d.digital_only = effect == &forever;
        let doc = replayed(&d.seal().unwrap());
        assert_eq!(doc["assertions"][0]["order"], order, "{effect}");
        assert_eq!(doc["assertions"][0]["zone"], "graveyard");
    }
}

/// REQ-ING-010a. A luminary without a single loyalty counter goes to the graveyard at once, and the
/// host of an Aura that sizes it by its mana value survives.
#[test]
fn req_ing_010_permanents_that_live_or_die_by_a_number() {
    let lands = json!({"op":"AND","conditions":[{"pred":"HAS_CARD_TYPE","value":{"name":"Land"}},
        {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]});
    let itself = json!({"pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}});
    for (set, zone) in [
        (
            json!({"counterMultiplier":"MATCHING_PERMANENTS","counterFilter":lands}),
            "graveyard",
        ),
        (
            json!({"counterMultiplier":"VALUE","counterValue":{"MEMORY":"controller.commandCasts"}}),
            "graveyard",
        ),
        (json!({}), "battlefield"),
    ] {
        let mut set = set;
        set["counterKind"] = json!("loyalty");
        set["counterCount"] = json!(1);
        let mut d = vanilla();
        let f = &mut d.faces[0];
        f.card_types = vec!["Luminary".into()];
        f.subtypes.clear();
        (f.power, f.toughness, f.loyalty) = (None, None, Some(0));
        f.abilities = serde_json::from_value(json!([{"kind":"REPLACEMENT","abilityId":"count",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":set}]}]))
        .unwrap();
        let doc = replayed(&d.seal().unwrap());
        assert_eq!(doc["assertions"][0]["zone"], zone, "{set}");
    }
    // It counts itself or not, depending on the moment: nothing is foretold.
    let rule = json!([{"kind":"REPLACEMENT","abilityId":"count",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},"replaceWith":[{"op":"MODIFY_EVENT",
        "set":{"counterKind":"loyalty","counterCount":1,"counterMultiplier":"MATCHING_PERMANENTS",
            "counterFilter":itself}}]}]);
    let mut d = vanilla();
    d.faces[0].card_types = vec!["Luminary".into()];
    d.faces[0].loyalty = Some(0);
    d.faces[0].abilities = serde_json::from_value(rule).unwrap();
    assert!(!fate::enters_without_loyalty(&d));

    let mut d = vanilla();
    let f = &mut d.faces[0];
    f.card_types = vec!["Enchantment".into()];
    f.subtypes = vec!["Aura".into()];
    (f.power, f.toughness) = (None, None);
    let size = json!({"ATTR":{"ref":"AFFECTED","attr":"MANA_VALUE"}});
    f.abilities = serde_json::from_value(json!([
        {"kind":"KEYWORD","abilityId":"host","keyword":"ENCHANT",
            "params":{"object":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}},
        {"kind":"STATIC","abilityId":"wake","effects":[
            {"type":"CHAR","layer":"4","affected":{"ref":"ENCHANTED"},
                "modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}},
            {"type":"CHAR","layer":"7b","affected":{"sameAsLayer":"4"},
                "modification":{"op":"SET_BASE_PT","power":size,"toughness":size}}]}
    ]))
    .unwrap();
    let doc = replayed(&d.seal().unwrap());
    assert_eq!(
        doc["assertions"][0]["contents"],
        json!(["subject", "target"])
    );
}

/// REQ-ING-010a; CR 601.2c. The replay finds the same legal target as the registration trial if the
/// target needs a past: an activated luminary, an attacker or a creature that another one blocked.
#[test]
fn req_ing_010_targets_with_a_past() {
    let one = |slot: u32, selector: Value| json!({"slot":slot,"min":1,"max":1,"selector":selector});
    let field = |test: Value| {
        let mut test = test;
        test["zones"] = json!(["BATTLEFIELD"]);
        test
    };
    let creature = json!({"pred":"IS_CREATURE"});
    let used = json!({"op":"OR","conditions":[{"op":"AND","conditions":[
        {"pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}},
        {"pred":"HAS_DESIGNATION","kind":"loyaltyActivatedThisTurn"}]},
        {"op":"AND","conditions":[creature,{"pred":"TAPPED"}]}]});
    let raider = json!({"op":"AND","conditions":[creature,
        {"pred":"ATTACKED_THIS_TURN","defender":{"ref":"CONTROLLER"}}]});
    let mut stopped = one(1, field(creature.clone()));
    stopped["previous"] = json!({"blockedByIt":true});
    let wall = json!({"pred":"HAS_SUBTYPE","value":{"name":"Wall"}});
    for targets in [
        json!([one(0, field(used))]),
        json!([one(0, field(raider))]),
        json!([one(0, field(wall)), stopped]),
    ] {
        let last = targets.as_array().unwrap().len() - 1;
        let doc = replayed(&sorcery(
            json!([{"kind":"SPELL","abilityId":"run","targets":targets,
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":last}}]}]),
        ));
        assert_eq!(doc["battlefield"].as_array().unwrap().len(), last + 1);
        assert_eq!(doc["assertions"][0]["contents"], json!(["subject"]));
    }
}

/// REQ-ING-010a; CR 122.1b, 705.1. The keywords of an entering permanent come from each of its entry
/// counters and from the form that the chooser or the seeded coin settles.
#[test]
fn req_ing_010_keywords_settled_on_entry() {
    let entry = |ops: Value| {
        let mut d = vanilla();
        d.faces[0].abilities = serde_json::from_value(json!([{"kind":"REPLACEMENT",
            "abilityId":"enter","match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":ops}]))
        .unwrap();
        replayed(&d.seal().unwrap())["assertions"][3]["expect"]["abilities"].clone()
    };
    let counter =
        |kind: &str| json!({"op":"MODIFY_EVENT","set":{"counterCount":1,"counterKind":kind}});
    assert_eq!(
        entry(json!([
            counter("+1/+1"),
            counter("flying"),
            counter("reach"),
            counter("shield")
        ])),
        json!(["FLYING", "REACH", "REPLACEMENT"])
    );
    let form = |id: &str, keyword: &str| {
        json!({"id":id,"except":{"power":3,"toughness":3},
            "grants":[{"kind":"KEYWORD","abilityId":"extra","keyword":keyword}]})
    };
    let forms = json!([form("a", "VIGILANCE"), form("b", "MENACE")]);
    assert_eq!(
        entry(json!([{"op":"ENTER_AS","forms":forms}])),
        json!(["REPLACEMENT", "VIGILANCE"])
    );
    let tossed = entry(json!([{"op":"ENTER_AS","forms":forms,"flipCoin":true}]));
    assert_eq!(tossed.as_array().unwrap().len(), 2, "{tossed}");
}
