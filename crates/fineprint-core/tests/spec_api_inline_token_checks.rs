// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Inline tokens, copy exceptions and `ADD_KEYWORD`s that can never work: the definition is
//! UNSUPPORTED with a fault naming the ability, an override holding one is refused, valid ones
//! are unaffected, and a match that admits one goes on (REQ-ING-007, REQ-ING-008, REQ-ING-009,
//! REQ-ING-010a, REQ-DSL-014, REQ-API-002; issue #433). Black-box: public engine API and DSL
//! JSON only; synthetic cards.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use std::panic::{AssertUnwindSafe, catch_unwind};

use fineprint_core::keywords::KeywordRegistry;
use fineprint_core::support::{CardOverride, Change, Selector};
use fineprint_dsl::card::{FaceKind, LayoutBehavior, SupportStatus};
use fineprint_dsl::vocab::RulesVocabulary;
use support::*;

/// The id of the card's own (outermost) ability. Unlikely to occur in a fault by chance.
const OWN: &str = "zq_own";
/// The id of a granted ability.
const INNER: &str = "zq_inner";

// ---------------------------------------------------------------------------------------------
// Instructions.

fn token(inline: Value) -> Value {
    json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1}, "inline": inline})
}
fn phrased(phrase: &str) -> Value {
    token(json!({"cardTypes": ["Creature"], "power": 1, "toughness": 1, "abilities": [phrase]}))
}
fn typed(card_types: &[&str], supertypes: &[&str], subtypes: &[&str]) -> Value {
    token(
        json!({"cardTypes": card_types, "supertypes": supertypes, "subtypes": subtypes,
        "power": 1, "toughness": 1}),
    )
}
fn copy(except: Value) -> Value {
    json!({"op": "CREATE_COPY_TOKEN", "of": of_type("Creature"), "except": except})
}
fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn add(keyword: &str, params: &Value) -> Value {
    let mut m = json!({"op": "ADD_KEYWORD", "keyword": keyword});
    if !params.is_null() {
        m["params"] = params.clone();
    }
    m
}
fn node(modification: Value) -> Value {
    json!({"type": "CHAR", "layer": "6", "affected": creatures(), "modification": modification})
}
fn continuous(modification: Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [node(modification)]})
}

// ---------------------------------------------------------------------------------------------
// Placements.

fn spell_ability(effect: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": OWN, "effect": [effect]})
}
fn if_then(effect: Value) -> Value {
    spell_ability(json!({"op": "IF", "cond": always(false), "then": [effect]}))
}
fn if_else(effect: Value) -> Value {
    spell_ability(json!({"op": "IF", "cond": always(true), "then": [gain(1)], "else": [effect]}))
}
fn activated_as(id: &str, effect: Value) -> Value {
    activated(id, json!([mana("{0}")]), json!([effect]))
}
fn triggered_as(id: &str, effect: Value) -> Value {
    triggered(
        id,
        json!({"kind": "ENTERS", "subject": itself()}),
        json!([effect]),
    )
}
fn activated_own(effect: Value) -> Value {
    activated_as(OWN, effect)
}
fn triggered_own(effect: Value) -> Value {
    triggered_as(OWN, effect)
}
fn static_own(modification: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": OWN, "effects": [node(modification)]})
}
fn granted_activated(effect: Value) -> Value {
    static_own(json!({"op": "ADD_ABILITY", "ability": activated_as(INNER, effect)}))
}
fn granted_triggered(effect: Value) -> Value {
    static_own(json!({"op": "ADD_ABILITY", "ability": triggered_as(INNER, effect)}))
}

type Place = (&'static str, fn(Value) -> Value);

/// The places of a resolved instruction.
const PLACES: [Place; 7] = [
    ("spell", spell_ability),
    ("branch not taken (then)", if_then),
    ("branch not taken (else)", if_else),
    ("activated", activated_own),
    ("triggered", triggered_own),
    ("granted activated", granted_activated),
    ("granted triggered", granted_triggered),
];

/// A card holding one ability: a sorcery for a SPELL ability, else an artifact.
fn holder(ability: Value) -> CardDefinitionDSL {
    let kind = if ability["kind"] == "SPELL" {
        "Sorcery"
    } else {
        "Artifact"
    };
    card(THING, kind, &[], "{0}", json!([ability]))
}
/// An artifact whose back face holds `ability`.
fn back_holder(ability: Value) -> CardDefinitionDSL {
    let mut d = thing(json!([]));
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.back".into();
    back.mana_cost = None;
    back.abilities = serde_json::from_value(json!([ability])).unwrap();
    d.faces.push(back);
    d.layout = LayoutBehavior::DfcNonmodal;
    d.seal().unwrap()
}

// ---------------------------------------------------------------------------------------------
// Checks. Each returns what is wrong, so one run shows every gap.

fn guarded(run: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| Err("panicked".into()))
}
fn support_of(engine: &RulesEngine) -> (SupportStatus, Vec<String>) {
    let entry = engine
        .get_card_support_report()
        .into_iter()
        .find(|e| e.card_def_id == THING);
    match entry {
        Some(e) => (e.status, e.faults),
        None => (
            engine.card_definition(THING).unwrap().support_status,
            vec![],
        ),
    }
}
/// UNSUPPORTED, with one fault naming the card's own ability and containing every one of `also`
/// (a keyword id; "parameter" is matched without regard to case).
fn is_refused(d: CardDefinitionDSL, also: &[&str]) -> Result<(), String> {
    guarded(|| {
        let (engine, _) = register(&[d]);
        let (status, faults) = support_of(&engine);
        let named = faults.iter().any(|f| {
            f.contains(OWN)
                && also.iter().all(|a| {
                    if *a == "parameter" {
                        f.to_lowercase().contains(a)
                    } else {
                        f.contains(a)
                    }
                })
        });
        if status == SupportStatus::Unsupported && named {
            Ok(())
        } else {
            Err(format!("{status:?} {faults:?}"))
        }
    })
}
fn is_accepted(d: CardDefinitionDSL) -> Result<(), String> {
    guarded(|| {
        let (engine, _) = register(&[d]);
        let (status, faults) = support_of(&engine);
        if status != SupportStatus::Unsupported && faults.is_empty() {
            Ok(())
        } else {
            Err(format!("{status:?} {faults:?}"))
        }
    })
}
/// Registers `old`, then overrides it with `change`: accepted, or rejected with a reason and
/// nothing changed, as `accept` says.
fn overridden(old: &CardDefinitionDSL, change: Change, accept: bool) -> Result<(), String> {
    guarded(|| {
        let (mut engine, faults) = register(std::slice::from_ref(old));
        if !faults.is_empty() {
            return Err(format!("the old definition has faults: {faults:?}"));
        }
        let before = (
            engine.card_definition(THING).cloned().unwrap(),
            support_of(&engine),
        );
        let report = engine.register_card_overrides(vec![CardOverride {
            source_id: THING.into(),
            rules_text_hash: old.source.rules_text_hash.clone(),
            override_source: None,
            change,
            tests: vec![],
        }]);
        if accept {
            return if report.rejected.is_empty() && report.accepted.len() == 1 {
                Ok(())
            } else {
                Err(format!("control override not accepted: {report:?}"))
            };
        }
        if !report.accepted.is_empty() || report.rejected.len() != 1 {
            return Err(format!("override not refused: {report:?}"));
        }
        if report.rejected[0].reason.is_empty() {
            return Err("refused without a reason".into());
        }
        if engine.card_definition(THING) != Some(&before.0) || support_of(&engine) != before.1 {
            return Err("a refused override changed the definition".into());
        }
        Ok(())
    })
}
fn full(d: CardDefinitionDSL) -> Change {
    Change::Definition(Box::new(d))
}
fn one(ability: Value) -> Change {
    Change::Ability(
        Selector::Id(OWN.into()),
        Box::new(serde_json::from_value(ability).unwrap()),
    )
}
#[track_caller]
fn assert_none(failures: &[String], total: usize) {
    assert!(total > 0);
    assert!(
        failures.is_empty(),
        "{} of {total} checks fail:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A refused case: label, the bad instruction (or modification), what a fault also contains.
type Bad = (String, Value, Vec<&'static str>);

/// Registration of every bad instruction in every place.
fn registration_refuses(cases: &[Bad], places: &[Place], back: bool) {
    let (mut failures, mut total) = (vec![], 0);
    for (name, bad, also) in cases {
        for (place, shape) in places {
            total += 1;
            if let Err(e) = is_refused(holder(shape(bad.clone())), also) {
                failures.push(format!("{name}, {place}: {e}"));
            }
        }
        if back {
            total += 1;
            if let Err(e) = is_refused(back_holder(triggered_own(bad.clone())), also) {
                failures.push(format!("{name}, on the card's back face: {e}"));
            }
        }
    }
    assert_none(&failures, total);
}
/// Overrides (full definition and single ability) with every bad instruction in every place; the
/// same override with `good` is accepted.
fn override_refuses(cases: &[Bad], places: &[Place], good: &Value) {
    let (mut failures, mut total) = (vec![], 0);
    for (place, shape) in places {
        let old = holder(shape(good.clone()));
        for (how, change) in [
            ("definition", full(holder(shape(good.clone())))),
            ("ability", one(shape(good.clone()))),
        ] {
            total += 1;
            if let Err(e) = overridden(&old, change, true) {
                failures.push(format!("control, {place}, {how}: {e}"));
            }
        }
        for (name, bad, _) in cases {
            for (how, change) in [
                ("definition", full(holder(shape(bad.clone())))),
                ("ability", one(shape(bad.clone()))),
            ] {
                total += 1;
                if let Err(e) = overridden(&old, change, false) {
                    failures.push(format!("{name}, {place}, {how}: {e}"));
                }
            }
        }
    }
    assert_none(&failures, total);
}

// ---------------------------------------------------------------------------------------------
// The refused cases.

const PHRASES: [(&str, &str); 8] = [
    ("afterlife 1", "AFTERLIFE"),
    ("fabricate 1", "FABRICATE"),
    ("modular 1", "MODULAR"),
    ("vanishing 2", "VANISHING"),
    ("fading 2", "FADING"),
    ("ward 2", "WARD"),
    ("ward", "WARD"),
    ("protection from red", "PROTECTION"),
];
fn bad_phrases() -> Vec<Bad> {
    PHRASES
        .iter()
        .map(|(p, id)| (format!("phrase {p:?}"), phrased(p), vec![*id, "parameter"]))
        .collect()
}
fn bad_type_lines() -> Vec<Bad> {
    [
        ("unknown card type", typed(&["Nonsense"], &[], &[])),
        (
            "unknown card type beside a known one",
            typed(&["Artifact", "Nonsense"], &[], &[]),
        ),
        (
            "unknown supertype",
            typed(&["Creature"], &["Nonsense"], &[]),
        ),
        ("unknown subtype", typed(&["Creature"], &[], &["Nonsense"])),
        (
            "creature subtype on an Artifact",
            typed(&["Artifact"], &[], &["Zombie"]),
        ),
        (
            "artifact subtype on a Creature",
            typed(&["Creature"], &[], &["Treasure"]),
        ),
        (
            "enchantment subtype on an Artifact",
            typed(&["Artifact"], &[], &["Aura"]),
        ),
        (
            "land subtype on a Creature",
            typed(&["Creature"], &[], &["Forest"]),
        ),
        (
            "one subtype of two does not belong",
            typed(&["Artifact"], &[], &["Treasure", "Zombie"]),
        ),
    ]
    .into_iter()
    .map(|(n, v)| (n.to_owned(), v, vec![]))
    .collect()
}
fn bad_excepts() -> Vec<Bad> {
    let mut all: Vec<(String, Value)> = [
        json!({"cardTypes": ["Nonsense"]}),
        json!({"cardTypes": ["Creature", "Nonsense"]}),
        json!({"addCardTypes": ["Nonsense"]}),
        json!({"addSubtypes": ["Nonsense"]}),
        json!({"counters": {"": 1}}),
        // The two ability keys are refused whatever they hold.
        json!({"abilities": ["flying"]}),
        json!({"addAbilities": ["flying"]}),
    ]
    .into_iter()
    .map(|e| (format!("except {e}"), copy(e)))
    .collect();
    for key in ["abilities", "addAbilities"] {
        for (phrase, _) in PHRASES {
            let e = json!({ key: [phrase] });
            all.push((format!("except {e}"), copy(e)));
        }
    }
    all.into_iter().map(|(n, v)| (n, v, vec![])).collect()
}
fn bad_keywords() -> Vec<(String, Value, Vec<&'static str>)> {
    [
        ("WARD", Value::Null, "WARD"),
        ("AFTERLIFE", Value::Null, "AFTERLIFE"),
        ("CYCLING", Value::Null, "CYCLING"),
        ("AFTERLIFE", json!({"n": "x"}), "AFTERLIFE"),
        ("AFTERLIFE", json!({"n": 1, "zzz": 2}), "AFTERLIFE"),
        ("PROTECTION_FROM_RED", Value::Null, "PROTECTION"),
    ]
    .into_iter()
    .map(|(k, p, id)| {
        (
            format!("ADD_KEYWORD {k} {p}"),
            add(k, &p),
            vec![id, "parameter"],
        )
    })
    .collect()
}
/// The same cases as resolved effects.
fn bad_keyword_effects() -> Vec<Bad> {
    bad_keywords()
        .into_iter()
        .map(|(n, m, also)| (n, continuous(m), also))
        .collect()
}
const STATIC: [Place; 1] = [("static", static_own)];

// ---------------------------------------------------------------------------------------------
// 1. Inline token phrases.

/// REQ-ING-007, REQ-ING-008, REQ-ING-009, REQ-ING-010a, REQ-DSL-014: a phrase that needs a
/// parameter the token cannot supply, at registration.
#[test]
fn req_ing_008_009_010a_dsl_014_refused_phrase_is_unsupported() {
    registration_refuses(&bad_phrases(), &PLACES, true);
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-014: the same as an override.
#[test]
fn req_ing_007_008_dsl_014_refused_phrase_override_is_rejected() {
    override_refuses(&bad_phrases(), &PLACES, &phrased("flying"));
}

// ---------------------------------------------------------------------------------------------
// 2. Token type lines. (An inline token specification cannot state a back face.)

/// REQ-ING-007, REQ-ING-008, REQ-ING-009, REQ-ING-010a: an impossible type line, at
/// registration.
#[test]
fn req_ing_008_009_010a_bad_type_line_is_unsupported() {
    registration_refuses(&bad_type_lines(), &PLACES, true);
}

/// REQ-ING-007, REQ-ING-008: the same as an override.
#[test]
fn req_ing_007_008_bad_type_line_override_is_rejected() {
    override_refuses(
        &bad_type_lines(),
        &PLACES,
        &typed(&["Creature"], &["Legendary"], &["Zombie"]),
    );
}

/// REQ-ING-008: the inline specification has no back face: every spelling of one is refused.
#[test]
fn req_ing_008_inline_back_face_is_unsupported() {
    let cases: Vec<Bad> = ["back", "backFace", "faces"]
        .iter()
        .map(|key| {
            let mut inline = json!({"cardTypes": ["Artifact"]});
            inline[*key] = json!({"cardTypes": ["Nonsense"]});
            (format!("key {key}"), token(inline), vec![])
        })
        .collect();
    registration_refuses(&cases, &PLACES[..1], false);
}

// ---------------------------------------------------------------------------------------------
// 3. Copy exceptions.

/// REQ-ING-007, REQ-ING-008, REQ-ING-009, REQ-ING-010a (CR 707.9): a copy exception that can
/// never work, at registration.
#[test]
fn req_ing_008_009_010a_bad_copy_exception_is_unsupported() {
    registration_refuses(&bad_excepts(), &PLACES, true);
}

/// REQ-ING-007, REQ-ING-008 (CR 707.9): the same as an override.
#[test]
fn req_ing_007_008_bad_copy_exception_override_is_rejected() {
    override_refuses(&bad_excepts(), &PLACES, &copy(json!({"power": 4})));
}

// ---------------------------------------------------------------------------------------------
// 4. ADD_KEYWORD.

/// REQ-ING-007, REQ-ING-008, REQ-ING-009, REQ-ING-010a, REQ-DSL-014: a static ability.
#[test]
fn req_ing_008_dsl_014_static_add_keyword_is_unsupported() {
    registration_refuses(&bad_keywords(), &STATIC, false);
}

/// REQ-ING-007, REQ-ING-008, REQ-ING-009, REQ-ING-010a, REQ-DSL-014: a resolved effect.
#[test]
fn req_ing_008_009_010a_dsl_014_resolved_add_keyword_is_unsupported() {
    registration_refuses(&bad_keyword_effects(), &PLACES, true);
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-014: overrides of a static ability.
#[test]
fn req_ing_007_dsl_014_static_add_keyword_override_is_rejected() {
    override_refuses(&bad_keywords(), &STATIC, &add("FLYING", &Value::Null));
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-014: overrides of resolved effects.
#[test]
fn req_ing_007_dsl_014_resolved_add_keyword_override_is_rejected() {
    override_refuses(
        &bad_keyword_effects(),
        &PLACES,
        &continuous(add("FLYING", &Value::Null)),
    );
}

// ---------------------------------------------------------------------------------------------
// 5. Controls.

fn controls(cases: Vec<(String, Value)>, places: &[Place]) {
    let (mut failures, mut total) = (vec![], 0);
    for (name, effect) in &cases {
        for (place, shape) in places {
            total += 1;
            if let Err(e) = is_accepted(holder(shape(effect.clone()))) {
                failures.push(format!("{name}, {place}: {e}"));
            }
        }
    }
    assert_none(&failures, total);
}

/// REQ-ING-008: valid type lines.
#[test]
fn req_ing_008_control_valid_type_lines() {
    let mut cases = vec![
        (
            "legendary creature",
            typed(&["Creature"], &["Legendary"], &["Zombie"]),
        ),
        ("artifact", typed(&["Artifact"], &[], &["Treasure"])),
        ("enchantment", typed(&["Enchantment"], &[], &["Aura"])),
        ("basic land", typed(&["Land"], &["Basic"], &["Forest"])),
        ("kindred", typed(&["Kindred", "Artifact"], &[], &["Zombie"])),
        (
            "artifact creature with both subtypes",
            typed(&["Artifact", "Creature"], &[], &["Treasure", "Zombie"]),
        ),
        ("battle", typed(&["Battle"], &[], &["Siege"])),
        ("no subtype", typed(&["Creature"], &[], &[])),
    ]
    .into_iter()
    .map(|(n, v)| (n.to_owned(), v))
    .collect::<Vec<_>>();
    for s in ["Basic", "Legendary", "Ongoing", "Snow", "World"] {
        cases.push((s.to_owned(), typed(&["Creature"], &[s], &[])));
    }
    controls(cases, &PLACES);
}

/// REQ-ING-008, REQ-DSL-014: the phrase of every keyword macro without parameters.
///
/// The one exception is "read ahead": the trials of spells and of activated and triggered abilities
/// create the token, and refuse one that has this keyword and no chapter ability. That predates
/// issue #433 and is not about parameters. Where no trial creates the token, the phrase is accepted.
#[test]
fn req_ing_008_dsl_014_control_parameterless_keyword_phrases() {
    const EXCEPTION: &str = "read ahead";
    let registry = KeywordRegistry::with_all();
    let phrases: Vec<String> = registry
        .iter()
        .filter(|m| m.params.is_empty())
        .map(|m| m.id.to_lowercase().replace('_', " "))
        .collect();
    assert!(phrases.len() > 10, "{}", phrases.len());
    assert!(phrases.iter().any(|p| p == EXCEPTION), "{phrases:?}");
    let (mut failures, mut total) = (vec![], 0);
    for phrase in &phrases {
        for (place, shape) in PLACES {
            total += 1;
            let d = holder(shape(phrased(phrase)));
            let result =
                if phrase == EXCEPTION && ["spell", "activated", "triggered"].contains(&place) {
                    guarded(|| {
                        let (engine, _) = register(&[d]);
                        let (status, faults) = support_of(&engine);
                        let expected = status == SupportStatus::Unsupported
                            && faults.iter().any(|f| f.contains("missing chapter"))
                            && !faults
                                .iter()
                                .any(|f| f.to_lowercase().contains("parameter"));
                        if expected {
                            Ok(())
                        } else {
                            Err(format!("{status:?} {faults:?}"))
                        }
                    })
                } else {
                    is_accepted(d)
                };
            if let Err(e) = result {
                failures.push(format!("{phrase:?}, {place}: {e}"));
            }
        }
    }
    assert_none(&failures, total);
}

/// REQ-ING-008 (CR 111.10): every predefined token, by name, and an inline token of the same
/// types with each of its ability phrases, one at a time and all together.
#[test]
fn req_ing_008_control_predefined_tokens_and_their_phrases() {
    let vocabulary = RulesVocabulary::bundled().expect("the bundled vocabulary");
    assert!(!vocabulary.predefined_tokens.is_empty());
    let mut cases = vec![];
    for t in &vocabulary.predefined_tokens {
        cases.push((
            format!("predefined {}", t.name),
            json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": t.name, "count": lit(1)}),
        ));
        for (i, face) in json!(t)["faces"].as_array().unwrap().iter().enumerate() {
            let inline = |abilities: Value| {
                let mut inline = json!({"cardTypes": face["cardTypes"],
                    "supertypes": face["supertypes"], "subtypes": face["subtypes"],
                    "abilities": abilities});
                for k in ["power", "toughness"] {
                    if !face[k].is_null() {
                        inline[k] = face[k].clone();
                    }
                }
                token(inline)
            };
            let phrases = face["abilities"].as_array().unwrap();
            for (j, p) in phrases.iter().enumerate() {
                cases.push((
                    format!("{} face {i} phrase {j}", t.name),
                    inline(json!([p])),
                ));
            }
            cases.push((
                format!("{} face {i} all phrases", t.name),
                inline(json!(phrases)),
            ));
        }
    }
    controls(cases, &PLACES[..1]);
}

/// REQ-ING-008: an unknown phrase is not refused.
#[test]
fn req_ing_008_control_unknown_phrase() {
    controls(vec![("x".into(), phrased("x"))], &PLACES);
}

/// REQ-ING-007, REQ-ING-008 (CR 707.9): valid copy exceptions, at registration.
#[test]
fn req_ing_008_control_valid_copy_exceptions() {
    let cases = [
        json!({"power": 4, "toughness": 4}),
        json!({"names": ["test.copy"]}),
        json!({"cardTypes": ["Artifact", "Creature"]}),
        json!({"addCardTypes": ["Artifact"]}),
        json!({"addSubtypes": ["Zombie"]}),
        json!({"counters": {"+1/+1": 1}}),
    ]
    .into_iter()
    .map(|e| (format!("except {e}"), copy(e)))
    .collect();
    controls(cases, &PLACES);
}

fn good_keywords() -> Vec<(String, Value)> {
    [
        ("X_UNKNOWN", Value::Null),
        ("FLYING", Value::Null),
        (
            "WARD",
            json!({"cost": [{"cost": "PAY_MANA", "mana": "{2}"}]}),
        ),
        ("EQUIP", json!({"cost": "{1}"})),
        ("ENCHANT", json!({"what": "CREATURE"})),
    ]
    .into_iter()
    .map(|(k, p)| (format!("ADD_KEYWORD {k} {p}"), add(k, &p)))
    .collect()
}

/// REQ-ING-008, REQ-DSL-014: valid `ADD_KEYWORD`s in a static ability and in resolved effects.
#[test]
fn req_ing_008_dsl_014_control_add_keyword() {
    controls(good_keywords(), &STATIC);
    let resolved = good_keywords()
        .into_iter()
        .map(|(n, m)| (n, continuous(m)))
        .collect();
    controls(resolved, &PLACES);
}

// ---------------------------------------------------------------------------------------------
// 6. Play under the Warn policy.

/// A match goes on after `bad` resolves between two life gains: a public fault, no token, the
/// other effects happen, and the match can be saved and restored.
fn plays_on(cases: Vec<(String, Value)>) {
    let mut all = vec![];
    for (name, bad) in cases {
        let effect = json!([gain(1), bad, gain(2)]);
        all.push((
            format!("{name}, spell"),
            (
                false,
                holder(json!({"kind": "SPELL", "abilityId": OWN, "effect": effect})),
            ),
        ));
        all.push((
            format!("{name}, activated"),
            (
                true,
                holder(activated(OWN, json!([mana("{0}")]), effect.clone())),
            ),
        ));
    }
    each_case(all, |(is_activated, d)| {
        let mut l = open(&[d]);
        if is_activated {
            l.play(THING);
            let id = l.permanent(THING)["objectId"]
                .as_str()
                .unwrap()
                .trim_start_matches("OBJ_")
                .parse()
                .unwrap();
            assert_eq!(l.counted(), (0, 0), "a fault before the ability resolves");
            l.activate(ObjectId::new(id), OWN);
            l.resolve();
        } else {
            l.play(THING);
        }
        assert!(l.counted().0 >= 1, "no DEFINITION_ERROR: {:?}", l.faults);
        assert_eq!(l.counted().1, 0);
        assert_eq!(l.tokens(), 0, "a token was created");
        assert_eq!(l.t.life(1), 23, "the other effects happen");
        let mut again = l.restored();
        assert_eq!(again.hash(), l.hash());
        l.goes_on();
        again.goes_on();
    });
}

/// REQ-API-002, REQ-API-005, REQ-ING-008: a refused token phrase in play.
#[test]
fn req_api_002_005_ing_008_play_refused_phrase() {
    plays_on(
        PHRASES
            .iter()
            .map(|(p, _)| (format!("phrase {p:?}"), phrased(p)))
            .collect(),
    );
}

/// REQ-API-002, REQ-API-005, REQ-ING-008, REQ-DSL-014: a refused `ADD_KEYWORD` in play.
#[test]
fn req_api_002_005_ing_008_play_refused_add_keyword() {
    plays_on(
        bad_keyword_effects()
            .into_iter()
            .map(|(n, e, _)| (n, e))
            .collect(),
    );
}
