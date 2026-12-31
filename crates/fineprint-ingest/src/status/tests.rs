// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;
use crate::{import::normalize::normalize_card, tokenize::TokenizerConfig};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};
use std::{
    fs,
    sync::atomic::{AtomicU32, Ordering},
};

const ID: &str = "00000000-0000-0000-0000-000000000098";
fn record(text: &str) -> NormalizedCardRecord {
    normalize_card(&json!({"oracle_id":ID,"name":"Synthetic Subject","layout":"normal","type_line":"Creature","mana_cost":"{2}","power":"2","toughness":"2","oracle_text":text,"legalities":{"modern":"legal"}})).unwrap()
}

fn run(record: &NormalizedCardRecord, overrides: &Overrides, previous: &Build) -> Build {
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    build(
        std::slice::from_ref(record),
        &grammar,
        overrides,
        &previous.definitions,
    )
    .unwrap()
}
fn initial(record: &NormalizedCardRecord) -> Build {
    run(record, &Overrides::default(), &Build::default())
}

fn load(files: &[Value]) -> Result<Overrides, String> {
    static INDEX: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "fp98-{}-{}",
        std::process::id(),
        INDEX.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    for (i, file) in files.iter().enumerate() {
        fs::write(
            dir.join(format!("{i}.json")),
            file.as_str().map_or_else(|| file.to_string(), String::from),
        )
        .unwrap();
    }
    let result = Overrides::load(&dir);
    fs::remove_dir_all(dir).unwrap();
    result
}

fn full(d: &CardDefinitionDSL) -> Value {
    json!({"sourceId":ID,"rulesTextHash":d.source.rules_text_hash,"definition":d,"overrideSource":"client"})
}

// REQ-ING-012. All seven fields are independently framed, normalized and ordered.
#[test]
fn every_characteristic_changes_the_correct_face() {
    let face = record("Flying").faces.remove(0);
    let other = record("Haste").faces.remove(0);
    let pair = [face.clone(), other.clone()];
    for i in 0..7 {
        let mut changed = pair.clone();
        let f = &mut changed[1];
        match i {
            0 => f.rules_text = Some("Other".into()),
            1 => f.subtypes.push("Test".into()),
            2 => f.mana_cost_text = Some("{3}".into()),
            3 => f.power = Some("1".into()),
            4 => f.toughness = Some("1".into()),
            5 => f.loyalty = Some("1".into()),
            _ => f.defense = Some("1".into()),
        }
        assert_eq!(face_hash(&changed[0]), face_hash(&face));
        assert_ne!(face_hash(&changed[1]), face_hash(&other));
        assert_ne!(rules_text_hash(&changed), rules_text_hash(&pair));
    }
    assert_ne!(rules_text_hash(&pair), rules_text_hash(&[other, face]));
    assert_eq!(
        record("Flying\r\nHaste").rules_text_hash,
        record("Flying\nHaste").rules_text_hash
    );
}

// REQ-ING-007, REQ-ING-008, REQ-ING-012. No status or test evidence survives by declaration.
#[test]
fn stale_and_forged() {
    let input = record("");
    let base = initial(&input);
    let mut forged = base.definitions[ID].clone();
    assert_eq!(forged.support_status, SupportStatus::AutoParsed, "{base:?}");
    forged.support_status = SupportStatus::Verified;
    forged.source.verified_by = Some(vec!["1".repeat(64)]);
    let files = load(&[full(&forged.seal().unwrap())]).unwrap();
    let accepted = run(&input, &files, &base);
    let d = &accepted.definitions[ID];
    assert_eq!(d.source.origin, Origin::ClientOverride, "{accepted:?}");
    assert_eq!(d.source.override_source.as_deref(), Some("client"));
    assert_eq!(d.source.verified_by, None);
    assert_eq!(d.support_status, SupportStatus::AutoParsed);
    let mut changed = record("Flying");
    changed.rules_text_hash = input.rules_text_hash.clone();
    for source in [&files, &Overrides::default()] {
        let stale = run(&changed, source, &accepted);
        assert_eq!(
            stale.definitions[ID].support_status,
            SupportStatus::Partial,
            "{stale:?}"
        );
        assert!(stale.changes[ID].stale_override);
        assert!(stale.issues[ID][0].contains("stale override"));
        assert_eq!(stale.changes[ID].fields, ["faces[0].rules_text"]);
    }
    let fresh = run(&changed, &Overrides::default(), &base);
    assert!(!fresh.changes[ID].stale_override);
    assert_eq!(fresh.definitions[ID].faces[0].abilities.len(), 1);
    assert_eq!(
        fresh.definitions[ID].support_status,
        SupportStatus::AutoParsed,
        "{fresh:?}"
    );
    let newer = full(&fresh.definitions[ID]);
    let both = load(&[full(d), newer]).unwrap();
    assert_eq!(
        run(&changed, &both, &accepted).definitions[ID].support_status,
        SupportStatus::AutoParsed
    );
}

// REQ-ING-007. A partial override edits a single slot, by id or exact span.
#[test]
fn patch_and_residue() {
    let r = record("Flying\nHaste");
    let base = initial(&r);
    let abilities = &base.definitions[ID].faces[0].abilities;
    let a = abilities[0].base();
    let mut patch = json!({"sourceId":ID,"rulesTextHash":r.rules_text_hash,"ability":abilities[0],"abilityId":a.ability_id});
    for i in 0..2 {
        if i == 1 {
            patch.as_object_mut().unwrap().remove("abilityId");
            patch["face"] = json!(0);
            patch["textSpan"] = json!(a.text_span);
        }
        let effective = run(&r, &load(&[patch.clone()]).unwrap(), &base);
        let result = &effective.definitions[ID];
        assert_eq!(
            result.source.origin,
            Origin::ClientOverride,
            "{effective:?}"
        );
        assert_eq!(result.faces[0].abilities, *abilities);
    }
    let unknown = record("Puzzlement\nHaste");
    let partial = initial(&unknown);
    assert_eq!(
        partial.definitions[ID].support_status,
        SupportStatus::Partial,
        "{partial:?}"
    );
    patch["rulesTextHash"] = json!(unknown.rules_text_hash);
    let fixed = run(&unknown, &load(&[patch.clone()]).unwrap(), &partial);
    assert_eq!(
        fixed.definitions[ID].support_status,
        SupportStatus::AutoParsed,
        "{fixed:?}"
    );
    patch["face"] = json!(1);
    assert!(
        run(&unknown, &load(&[patch]).unwrap(), &partial).issues[ID][0]
            .contains("unknown ability span")
    );
}

// REQ-ING-008. Actual behavioral evidence is required and rechecked on every import.
#[test]
fn tests_must_run() {
    let r = record("");
    let base = initial(&r);
    let d = &base.definitions[ID];
    let mut submission = json!({"sourceId":ID,"rulesTextHash":r.rules_text_hash,"tests":[{
        "pzlVersion":1,"title":"subject characteristics","requirements":["REQ-ING-010"],"cr":[],
        "format":"testformat","rulesBaseline":fineprint_core::format::RULES_BASELINE,
        "cardDatabase":{"version":"1","definitionHashes":{(ID):d.definition_hash}},
        "prngSeed":1,"players":[{"id":"p1","life":20},{"id":"p2","life":20}],
        "battlefield":[{"id":"o","owner":"p1","card":ID}],"stack":[],
        "turn":{"number":1,"activePlayer":"p1","phase":"PRECOMBAT_MAIN","step":"MAIN"},
        "priority":"p1","script":[],
        "assertions":[{"kind":"characteristics","object":"o","expect":{"power":2}}]
    }]});
    let verified = run(&r, &load(&[submission.clone()]).unwrap(), &base);
    assert_eq!(
        verified.definitions[ID].support_status,
        SupportStatus::Verified,
        "{verified:?}"
    );
    assert_eq!(verified.behavioral_tests[ID].len(), 1);
    submission["tests"][0]["assertions"][0]["expect"]["power"] = json!(9);
    let failed = run(&r, &load(&[submission]).unwrap(), &verified);
    assert_eq!(
        failed.definitions[ID].support_status,
        SupportStatus::AutoParsed
    );
    assert!(!failed.issues[ID].is_empty());
    assert!(failed.behavioral_tests.is_empty());
}

// REQ-ING-007. Smoke failure leaves the valid parser definition intact.
#[test]
fn reject_smoke_and_lint() {
    let r = record("");
    let base = initial(&r);
    for error in ["smoke test", "FPL-COLOR-IDENTITY"] {
        let mut d = base.definitions[ID].clone();
        if error.starts_with("smoke") {
            d.faces[0].card_types = vec!["Unknown".into()];
        } else {
            d.color_identity = record_green_identity();
        }
        let rejected = run(&r, &load(&[full(&d.seal().unwrap())]).unwrap(), &base);
        assert_eq!(rejected.definitions, base.definitions, "{rejected:?}");
        assert!(rejected.issues[ID][0].contains(error), "{rejected:?}");
    }
}
fn record_green_identity() -> fineprint_dsl::card::ColorBitmask {
    normalize_card(&json!({"oracle_id":ID,"name":"Synthetic Green","type_line":"Creature","layout":"normal","mana_cost":"{G}"})).unwrap().color_identity
}

// REQ-ING-007, R12. Atomic schema and key checks.
#[test]
fn directory_errors() {
    let r = record("");
    let mut value = full(&initial(&r).definitions[ID]);
    assert!(load(&[value.clone(), value.clone()]).is_err());
    for invalid in [
        json!("garbage"),
        json!(null),
        json!({"sourceId":"bad","rulesTextHash":"no"}),
        json!({"sourceId":ID,"rulesTextHash":r.rules_text_hash,"tests":[null]}),
        json!("a".repeat(4 * 1024 * 1024 + 1)),
    ] {
        assert!(load(&[invalid]).is_err());
    }
    value["tests"] = json!(["{}"]);
    value["extra"] = json!(1);
    assert!(load(&[value.clone()]).is_err());
    value.as_object_mut().unwrap().remove("extra");
    value["definition"]["supportStatus"] = json!("VERIFIED");
    assert!(load(&[value]).is_err());
}

// REQ-ING-012. The stale selector must never patch unrelated replacement text.
// A new keyword cannot bypass the missing macro by supplying a sealed override.
#[test]
fn stale_span_and_unknown_keyword() {
    let input = record("Flying");
    let base = initial(&input);
    let ability = &base.definitions[ID].faces[0].abilities[0];
    let patch = json!({"sourceId":ID,"rulesTextHash":input.rules_text_hash,"ability":ability,"face":0,"textSpan":ability.base().text_span});
    let changed = record("Haste");
    let result = run(&changed, &load(&[patch]).unwrap(), &base);
    assert_eq!(
        result.definitions[ID].support_status,
        SupportStatus::Partial
    );
    assert_eq!(
        result.definitions[ID].faces,
        initial(&changed).definitions[ID].faces
    );
    let mut unsupported = input;
    unsupported
        .keywords
        .push("Synthetic unregistered keyword".into());
    let blocked = run(
        &unsupported,
        &load(&[full(&base.definitions[ID])]).unwrap(),
        &base,
    );
    assert_eq!(
        blocked.definitions[ID].support_status,
        SupportStatus::Unsupported
    );
    assert!(blocked.issues[ID][0].contains("macro required"));
}

// REQ-ING-007. Never infer precedence from filesystem enumeration order.
#[test]
fn keys_and_selectors_are_unambiguous() {
    let r = record("Flying, haste");
    let d = &initial(&r).definitions[ID];
    let a = &d.faces[0].abilities[0];
    let mut entry = json!({"sourceId":ID,"rulesTextHash":r.rules_text_hash,"ability":a,"face":0,"textSpan":a.base().text_span});
    let rejected = run(&r, &load(&[entry.clone()]).unwrap(), &Build::default());
    assert!(rejected.issues[ID][0].contains("ambiguous"));
    entry["textSpan"] = json!([8, 2]);
    assert!(load(&[entry]).is_err());
    let older = full(&initial(&record("")).definitions[ID]);
    let archive = load(&[older, full(d)]).unwrap();
    assert!(archive.lookup(ID, &"f".repeat(64)).is_err());
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    assert!(build(&[r.clone(), r], &grammar, &archive, &BTreeMap::new()).is_err());
}

/// REQ-ING-003. A planar trigger operates in command.
#[test]
fn supplementary_triggers_do_not_require_the_battlefield() {
    let card = normalize_card(&json!({
        "oracle_id":ID, "name":"Synthetic Plane", "layout":"planar",
        "type_line":"Plane", "oracle_text":"At the beginning of your upkeep, mill two cards."
    }))
    .unwrap();
    let built = initial(&card);
    let def = &built.definitions[ID];
    assert_eq!(
        json!(def.faces[0].abilities[0])["functionsIn"],
        json!(["COMMAND"])
    );
    assert_ne!(
        def.support_status,
        SupportStatus::Unsupported,
        "{:?}",
        built.issues
    );
}

/// REQ-ING-003, REQ-ING-010. Layout labels stay outside the type vocabulary.
#[test]
fn token_and_command_layouts_survive_registration_and_replay() {
    for (layout, line, rules) in [
        ("token", "Token Creature — Bird", "Flying"),
        ("normal", "Dungeon", ""),
        ("normal", "Conspiracy", ""),
        ("normal", "Conspiracy", "Hidden agenda"),
        (
            "emblem",
            "Emblem",
            "Whenever you draw a card, you gain 1 life.",
        ),
    ] {
        let mut raw = json!({"oracle_id":ID,"layout":layout,"name":"Synthetic marker","type_line":line,"oracle_text":rules});
        if layout == "token" {
            raw["power"] = json!("1");
            raw["toughness"] = json!("1");
            raw["keywords"] = json!(["Flying"]);
        }
        let built = initial(&normalize_card(&raw).unwrap());
        let def = &built.definitions[ID];
        assert_eq!(
            def.support_status,
            SupportStatus::AutoParsed,
            "{layout}: {:?} {:?}",
            built.issues,
            def.known_gaps
        );
        crate::tests::run_smoke(def).unwrap();
    }
    let mut input = record("");
    input.faces[0].subtypes = vec!["Time".into(), "Keeper".into()];
    let built = initial(&input);
    assert_eq!(built.definitions[ID].faces[0].subtypes, ["Time Keeper"]);
    assert_eq!(
        built.definitions[ID].support_status,
        SupportStatus::AutoParsed
    );
}

/// REQ-ING-008, CR 605.1a. Loyalty production uses the stack.
#[test]
fn loyalty_output_is_not_a_mana_ability() {
    let input=normalize_card(&json!({"oracle_id":ID,"name":"Synthetic Luminary","layout":"normal","type_line":"Luminary","loyalty":"3","mana_cost":"{2}","oracle_text":"+1: Add {R}{R}.","color_identity":["R"]})).unwrap();
    let built = initial(&input);
    let def = &built.definitions[ID];
    assert_eq!(
        def.support_status,
        SupportStatus::AutoParsed,
        "{:?} {:?}",
        built.issues,
        def.known_gaps
    );
    assert_eq!(
        def.faces[0].abilities[0].base().is_mana_ability,
        Some(false)
    );
    crate::tests::run_smoke(def).unwrap();
}

/// REQ-ING-008, CR 107.3m, 306.5b. A printed loyalty of X is the X paid; without one it is a gap.
#[test]
fn a_loyalty_of_x_is_what_was_paid() {
    let built = |cost: &str| {
        let input = normalize_card(&json!({"oracle_id":ID,"name":"Synthetic Luminary",
            "layout":"normal","type_line":"Luminary","loyalty":"X","mana_cost":cost,
            "oracle_text":"+1: Draw a card.","color_identity":[]}))
        .unwrap();
        initial(&input).definitions[ID].clone()
    };
    let def = built("{X}{2}");
    assert_eq!(def.support_status, SupportStatus::AutoParsed);
    assert_eq!(def.faces[0].loyalty, None);
    let entry = serde_json::to_value(def.faces[0].abilities.last()).unwrap();
    let set = &entry["replaceWith"][0]["set"];
    assert_eq!(
        *set,
        json!({"counterCountFrom":"X","counterKind":"loyalty"})
    );
    crate::tests::run_smoke(&def).unwrap();
    assert_eq!(built("{2}").support_status, SupportStatus::Partial);
}

#[test]
fn source_characteristics_follow_the_face_layout() {
    for (layout, back) in [
        ("transform", ""),
        ("flip", ""),
        ("split", "{3}"),
        ("modal_dfc", "{3}"),
    ] {
        let r = normalize_card(&json!({"oracle_id":ID,"name":"Trial","layout":layout,
        "card_faces":[
            {"name":"First","type_line":"Artifact","mana_cost":"{2}","oracle_text":""},
            {"name":"Second","type_line":"Artifact","mana_cost":back,"oracle_text":""}
        ]}))
        .unwrap();
        let built = initial(&r);
        assert!(
            built.definitions.contains_key(ID),
            "{layout}: {:?}",
            built.issues
        );
        assert!(
            !built
                .issues
                .values()
                .flatten()
                .any(|x| x.contains("FPL-MANA-VALUE")),
            "{layout}: {:?}",
            built.issues
        );
    }
}

#[test]
fn devoid_changes_color_but_keeps_mana_identity() {
    for (text, mismatch) in [("Devoid", false), ("Flying", true)] {
        let r = normalize_card(&json!({"oracle_id":ID,"name":"Trial","layout":"normal","type_line":"Creature",
            "mana_cost":"{U}","power":"2","toughness":"2","oracle_text":text,"keywords":[text],"colors":[],"color_identity":["U"]})).unwrap();
        let built = initial(&r);
        assert_eq!(built.definitions[ID].color_identity.bits(), 2);
        assert_eq!(
            built
                .issues
                .values()
                .flatten()
                .any(|x| x.contains("FPL-COLORS")),
            mismatch,
            "{:?}",
            built.issues
        );
    }
}

#[test]
fn prototype_materializes_printed_alternative() {
    let r = normalize_card(&json!({"oracle_id":ID,"name":"Trial","layout":"prototype","type_line":"Artifact Creature",
        "mana_cost":"{6}","power":"6","toughness":"6","oracle_text":"Prototype {2}{U} — 2/3\nFlying","keywords":["Prototype","Flying"],"colors":[],"color_identity":["U"]})).unwrap();
    let built = initial(&r);
    let def = &built.definitions[ID];
    assert_eq!(
        def.support_status,
        SupportStatus::AutoParsed,
        "{:?} {:?}",
        built.issues,
        def.known_gaps
    );
    assert_eq!(def.faces.len(), 2);
    assert_eq!(
        def.faces[1].power,
        Some(fineprint_dsl::card::ValueExpressionAST::Literal(2))
    );
    assert_eq!(
        def.faces[1].mana_cost,
        Some(fineprint_dsl::mana::ManaCostDSL::parse("{2}{U}").unwrap())
    );
    crate::tests::run_smoke(def).unwrap();
}

#[test]
fn partner_matches_the_deck_validator_marker() {
    for line in ["Partner", "Partner—Friends forever"] {
        let mut r = record(line);
        r.keywords = vec!["Partner".into()];
        let built = initial(&r);
        let d = &built.definitions[ID];
        assert_eq!(
            d.support_status,
            SupportStatus::AutoParsed,
            "{line}: {:?} {:?}",
            built.issues,
            d.known_gaps
        );
        let a = serde_json::to_value(&d.faces[0].abilities[0]).unwrap();
        assert_eq!(a["keyword"], "PARTNER");
        if line != "Partner" {
            assert_eq!(a["params"]["variant"], "friends forever");
        }
    }
}

#[test]
fn req_ing_006_pregame_permissions_are_not_play_effects() {
    let leader = initial(&record("Synthetic Subject can be your leader."));
    let def = &leader.definitions[ID];
    assert_eq!(
        def.support_status,
        SupportStatus::AutoParsed,
        "{:?}",
        leader.issues
    );
    assert!(def.leader_eligibility.as_ref().unwrap().eligible);
    for text in [
        "If Synthetic Subject is in your opening hand, you may begin the game with it on the battlefield.",
        "Partner with Synthetic Unit, Lead",
        "Choose a Background",
        "Doctor's companion",
    ] {
        let b = initial(&record(text));
        let d = &b.definitions[ID];
        assert_eq!(
            d.support_status,
            SupportStatus::AutoParsed,
            "{text} {:?}",
            b.issues
        );
        assert!(d.leader_eligibility.is_none());
    }
    for line in [
        "Synthetic Subject can be your leader if you control a token.",
        "If Synthetic Subject is in your opening hand, you may begin the game with it on the battlefield tapped.",
    ] {
        let b = initial(&record(line));
        assert_ne!(b.definitions[ID].support_status, SupportStatus::AutoParsed);
        assert!(b.definitions[ID].leader_eligibility.is_none());
    }
}

/// REQ-ING-010. CR 208.2b, 614.12a. The permanent's own entry can define a printed star.
#[test]
fn req_ing_010_entry_defines_a_printed_star() {
    let ability = |affected: Value| {
        serde_json::from_value::<fineprint_dsl::ability::AbilityAST>(json!({
            "kind":"REPLACEMENT","abilityId":"test.size",
            "match":{"event":"ENTERS","affected":affected},
            "replaceWith":[{"op":"INSTEAD","instructions":[{"op":"DESTROY",
                "objects":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"}}]},
                {"op":"MODIFY_EVENT","set":{"basePower":"entry.moved"}}]}))
        .unwrap()
    };
    let own = [ability(json!({"ref":"SELF"}))];
    assert!(parse::entry_sizes(&own, "basePower"));
    assert!(!parse::entry_sizes(&own, "baseToughness"));
    let others = [ability(
        json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
    )];
    assert!(!parse::entry_sizes(&others, "basePower"));
}
