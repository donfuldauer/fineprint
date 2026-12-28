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
        assert_eq!(
            helper.get("controller").unwrap_or(&helper["owner"]),
            controller
        );
    }
}
