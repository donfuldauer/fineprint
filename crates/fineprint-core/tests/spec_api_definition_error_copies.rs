// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Exceptions of a token copy that fit some objects and not others (REQ-ING-008, REQ-ING-010,
//! REQ-DSL-010). Registration refuses an exception only if no object that could be copied would
//! give a valid token; a copy that doesn't fit the object really copied is left out in the match,
//! with one public fault (REQ-CAST-002, by analogy with CR 101.3 and 609.3). Public API only;
//! synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_dsl::vocab::RulesVocabulary;
use support::*;

/// The card types of a permanent, and so of a token.
const PERMANENTS: [&str; 6] = [
    "Artifact",
    "Battle",
    "Creature",
    "Enchantment",
    "Land",
    "Luminary",
];

/// The id of the permanent of this type that is copied.
fn source_id(kind: &str) -> String {
    format!("test.source_{}", kind.to_lowercase())
}
const SUPERTYPES: [&str; 4] = ["Basic", "Legendary", "Snow", "World"];
fn counter_id(supertype: &str) -> String {
    format!("test.count_{}", supertype.to_lowercase())
}
/// "Gain 1 life for each token with this supertype."
fn counter(supertype: &str) -> CardDefinitionDSL {
    let tokens = both(&[
        json!({"pred": "IS_TOKEN"}),
        json!({"pred": "HAS_SUPERTYPE", "value": {"name": supertype}}),
    ]);
    let count = json!({"COUNT": within("BATTLEFIELD", tokens)});
    ritual(&counter_id(supertype), json!([gains(count)]))
}
fn source(kind: &str) -> CardDefinitionDSL {
    let mut c = card(&source_id(kind), kind, &[], "{0}", json!([]));
    c.faces[0].loyalty = (kind == "Luminary").then_some(3);
    c.faces[0].defense = (kind == "Battle").then_some(3);
    c.seal().unwrap()
}
/// "Gain 1 life. Create a token that's a copy of each of `of`, except `except`. Gain 2 life."
fn copying(of: Value, except: &Value) -> Value {
    json!([gain(1), {"op": "CREATE_COPY_TOKEN", "of": of, "except": except}, gain(2)])
}
/// The nontoken permanents of this type, apart from [`THING`]: it is legendary.
fn sources(kind: &str) -> Value {
    let legendary = json!({"pred": "HAS_SUPERTYPE", "value": {"name": "Legendary"}});
    within(
        "BATTLEFIELD",
        both(&[
            has_type(kind),
            json!({"op": "NOT", "condition": {"pred": "IS_TOKEN"}}),
            json!({"op": "NOT", "condition": legendary}),
        ]),
    )
}
/// The effect in a SPELL, a TRIGGERED and an ACTIVATED ability.
fn places(effect: &Value) -> [(&'static str, CardDefinitionDSL); 3] {
    let legendary = |abilities: Value| {
        let mut c = thing(abilities);
        c.faces[0].supertypes = vec!["Legendary".into()];
        c.seal().unwrap()
    };
    [
        ("spell", ritual(THING, effect.clone())),
        ("triggered", legendary(json!([enters(effect.clone())]))),
        (
            "activated",
            legendary(json!([activated("run", json!([tap()]), effect.clone())])),
        ),
    ]
}
fn faults_of(card: &CardDefinitionDSL) -> Vec<String> {
    register(std::slice::from_ref(card)).1
}
/// The match after the effect of `card` with one permanent of each of `kinds` there.
fn played(card: CardDefinitionDSL, place: &str, kinds: &[&str]) -> Live {
    let mut all: Vec<_> = kinds.iter().map(|k| source(k)).collect();
    all.push(card);
    all.extend(SUPERTYPES.map(counter));
    let mut l = open(&all);
    for k in kinds {
        if ["Battle", "Luminary"].contains(k) {
            // They enter with counters when they are cast.
            l.play(&source_id(k));
        } else {
            field(&mut l.t, &source_id(k));
        }
    }
    l.play(THING);
    if place == "activated" {
        assert_eq!((l.life(), l.tokens()), ((20, 20), 0));
        let it = found(&l.t, "battlefield", THING);
        l.activate(it, "run");
        l.resolve();
    }
    for k in kinds {
        assert_eq!(l.t.count("battlefield", &source_id(k)), 1);
    }
    l
}
/// The characteristics of the one token.
#[track_caller]
fn the_token(l: &Live) -> Value {
    let v = l.t.view();
    let all: Vec<&Value> = v["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| {
            !o["cardDefId"]
                .as_str()
                .is_some_and(|d| d.starts_with("test."))
        })
        .collect();
    assert_eq!(all.len(), 1, "{all:?}");
    all[0]["evaluatedCharacteristics"].clone()
}
fn words(v: &Value) -> Vec<String> {
    let mut all: Vec<String> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_lowercase())
        .collect();
    all.sort();
    all
}

/// A copy of a permanent of the type `of` with the exceptions, and what the token then is.
struct Fits {
    of: &'static str,
    except: Value,
    supertypes: Vec<&'static str>,
    types: Vec<&'static str>,
    subtypes: Vec<String>,
}
fn fits(of: &'static str, except: Value, types: &[&'static str], subtypes: &[&str]) -> Fits {
    Fits {
        of,
        except,
        supertypes: vec![],
        types: types.to_vec(),
        subtypes: subtypes.iter().map(|s| (*s).to_owned()).collect(),
    }
}
/// Every case registers without a fault in every place, and the copy is made there.
fn all_fit(cases: Vec<Fits>) {
    let cases = cases.into_iter().flat_map(|c| {
        let c = std::rc::Rc::new(c);
        places(&copying(sources(c.of), &c.except)).map(|(place, card)| {
            let name = format!("{}, {}, {place}", c.of, c.except);
            (name, (c.clone(), place, card))
        })
    });
    each_case(cases, |(c, place, card)| {
        assert_eq!(faults_of(&card), Vec::<String>::new());
        let mut l = played(card, place, &[c.of]);
        let token = the_token(&l);
        let lower = |all: &[&str]| {
            let mut all: Vec<_> = all.iter().map(|w| w.to_lowercase()).collect();
            all.sort();
            all
        };
        let subtypes: Vec<&str> = c.subtypes.iter().map(String::as_str).collect();
        assert_eq!(words(&token["cardTypes"]), lower(&c.types));
        assert_eq!(words(&token["subtypes"]), lower(&subtypes));
        assert_eq!((l.life(), l.counted()), ((23, 20), (0, 0)));
        // A view doesn't show supertypes, so a spell counts the tokens that have each.
        let mut life = 23;
        for supertype in SUPERTYPES {
            l.play(&counter_id(supertype));
            life += i64::from(c.supertypes.contains(&supertype));
            assert_eq!(l.t.life(1), life, "{supertype}");
        }
        l.goes_on();
    });
}

/// REQ-ING-008, REQ-DSL-010, CR 707.9a: the two reported cards.
#[test]
fn req_ing_008_an_equipment_and_a_forest() {
    all_fit(vec![
        fits(
            "Artifact",
            json!({"addSubtypes": ["Equipment"]}),
            &["Artifact"],
            &["Equipment"],
        ),
        fits(
            "Land",
            json!({"addSubtypes": ["Forest"]}),
            &["Land"],
            &["Forest"],
        ),
        fits(
            "Land",
            json!({"subtypes": ["Forest"]}),
            &["Land"],
            &["Forest"],
        ),
    ]);
}

/// REQ-ING-008, REQ-DSL-010, CR 707.9a: a subtype of every card type that a permanent can have,
/// set and added.
#[test]
fn req_ing_008_a_subtype_of_each_card_type() {
    let vocabulary = RulesVocabulary::bundled().unwrap();
    let mut cases = vec![];
    for kind in PERMANENTS {
        // The last one: the first enchantment type would need something to enchant.
        let subtype = vocabulary.subtypes_of(kind).last().unwrap();
        for key in ["subtypes", "addSubtypes"] {
            cases.push(fits(kind, json!({key: [subtype]}), &[kind], &[subtype]));
        }
    }
    all_fit(cases);
}

/// REQ-ING-008, REQ-DSL-010: registration accepts every subtype of those card types.
#[test]
fn req_ing_008_every_subtype_of_a_permanent_registers() {
    let vocabulary = RulesVocabulary::bundled().unwrap();
    for kind in PERMANENTS {
        let mut refused = vec![];
        let mut count = 0;
        for subtype in vocabulary.subtypes_of(kind) {
            count += 1;
            let effect = copying(sources(kind), &json!({"addSubtypes": [subtype]}));
            if !faults_of(&ritual(THING, effect)).is_empty() {
                refused.push(subtype);
            }
        }
        assert!(count > 0, "{kind}");
        assert!(refused.is_empty(), "{kind}: {refused:?}");
    }
}

/// REQ-ING-008, REQ-DSL-010, CR 707.9a: supertypes, set and added, alone and with a subtype.
#[test]
fn req_ing_008_supertypes() {
    let mut cases = vec![];
    for supertype in SUPERTYPES {
        for key in ["supertypes", "addSupertypes"] {
            let mut alone = fits("Land", json!({key: [supertype]}), &["Land"], &[]);
            alone.supertypes = vec![supertype];
            cases.push(alone);
            let both = json!({key: [supertype], "addSubtypes": ["Forest"]});
            let mut both = fits("Land", both, &["Land"], &["Forest"]);
            both.supertypes = vec![supertype];
            cases.push(both);
        }
    }
    all_fit(cases);
}

/// REQ-ING-008, REQ-DSL-010, CR 707.9a: exceptions that name the card types too. What is set
/// decides, whatever is copied; what is added makes room for its subtypes.
#[test]
fn req_ing_008_card_types_with_matching_subtypes() {
    all_fit(vec![
        fits(
            "Artifact",
            json!({"cardTypes": ["Land"], "subtypes": ["Forest"]}),
            &["Land"],
            &["Forest"],
        ),
        fits(
            "Artifact",
            json!({"cardTypes": ["Land"], "addSubtypes": ["Forest"]}),
            &["Land"],
            &["Forest"],
        ),
        fits(
            "Creature",
            json!({"cardTypes": ["Artifact"], "subtypes": ["Equipment"]}),
            &["Artifact"],
            &["Equipment"],
        ),
        fits(
            "Creature",
            json!({"addCardTypes": ["Artifact"], "addSubtypes": ["Equipment"]}),
            &["Artifact", "Creature"],
            &["Equipment"],
        ),
        // The added type has nothing to do with the subtype.
        fits(
            "Artifact",
            json!({"addCardTypes": ["Creature"], "addSubtypes": ["Equipment"], "power": 1,
                "toughness": 1}),
            &["Artifact", "Creature"],
            &["Equipment"],
        ),
        fits(
            "Land",
            json!({"addCardTypes": ["Artifact"], "addSubtypes": ["Forest", "Equipment"]}),
            &["Artifact", "Land"],
            &["Equipment", "Forest"],
        ),
    ]);
}

/// REQ-ING-008, REQ-DSL-010, CR 707.9a: subtypes that only an object with two card types has room
/// for. Such an object can be copied, so registration accepts them.
#[test]
fn req_ing_008_subtypes_of_an_object_with_two_card_types() {
    for (types, subtypes) in [
        (["Artifact", "Land"], ["Equipment", "Forest"]),
        (["Creature", "Enchantment"], ["Goblin", "Shrine"]),
    ] {
        let mut double = source(types[0]);
        double.faces[0].card_types = types.map(str::to_owned).to_vec();
        let double = double.seal().unwrap();
        for key in ["subtypes", "addSubtypes"] {
            let effect = copying(sources(types[0]), &json!({key: subtypes}));
            let spell = ritual(THING, effect);
            assert_eq!(faults_of(&spell), Vec::<String>::new(), "{subtypes:?}");
            let mut l = open(&[double.clone(), spell]);
            field(&mut l.t, &source_id(types[0]));
            l.play(THING);
            let token = the_token(&l);
            assert_eq!(words(&token["cardTypes"]), types.map(str::to_lowercase));
            assert_eq!(words(&token["subtypes"]), subtypes.map(str::to_lowercase));
            assert_eq!((l.life(), l.counted()), ((23, 20), (0, 0)));
            l.goes_on();
        }
    }
}

/// REQ-ING-008, REQ-CAST-002, REQ-NET-004: exceptions that fit another object than the one that
/// is copied. The definition registers; in the match the copy is left out with one public fault,
/// what stands before and after it is carried out, and the match goes on.
#[test]
fn req_cast_002_a_copy_that_does_not_fit_is_left_out() {
    let equipment = json!({"addSubtypes": ["Equipment"]});
    let forest = json!({"subtypes": ["Forest"]});
    let both = json!({"addSubtypes": ["Forest", "Equipment"]});
    let mut cases = vec![];
    for (of, except) in [
        ("Creature", &equipment),
        ("Land", &equipment),
        ("Artifact", &forest),
        ("Creature", &forest),
        // Only an artifact land has room for these.
        ("Artifact", &both),
        ("Land", &both),
    ] {
        for (place, card) in places(&copying(sources(of), except)) {
            cases.push((format!("{of}, {except}, {place}"), (of, place, card)));
        }
    }
    each_case(cases, |(of, place, card)| {
        assert_eq!(faults_of(&card), Vec::<String>::new());
        let mut l = played(card, place, &[of]);
        assert_eq!((l.life(), l.tokens(), l.counted()), ((23, 20), 0, (1, 0)));
        l.goes_on();
    });
}

/// REQ-CAST-002, REQ-NET-004: one instruction copies an object that fits and one that doesn't: it
/// is left out as a whole, with one fault.
#[test]
fn req_cast_002_one_of_two_copies_does_not_fit() {
    let of = json!({"op": "OR", "conditions": [has_type("Artifact"), has_type("Creature")]});
    let effect = copying(
        within("BATTLEFIELD", of),
        &json!({"addSubtypes": ["Equipment"]}),
    );
    let card = ritual(THING, effect);
    assert_eq!(faults_of(&card), Vec::<String>::new());
    let mut l = played(card, "spell", &["Artifact", "Creature"]);
    assert_eq!((l.life(), l.tokens(), l.counted()), ((23, 20), 0, (1, 0)));
    l.goes_on();
}

/// REQ-ING-008, REQ-ING-010: values that no copied object makes valid are refused in every place.
/// Let in all the same, the copy is left out with one public fault.
#[test]
fn req_ing_008_exceptions_that_fit_no_object() {
    let mut cases = vec![];
    for except in [
        json!({"addSubtypes": ["Nonsense"]}),
        json!({"subtypes": ["Nonsense"]}),
        json!({"addSubtypes": ["Equipment", "Nonsense"]}),
        json!({"addSubtypes": [""]}),
        // The card types are set, so no object can add the missing one.
        json!({"cardTypes": ["Artifact"], "subtypes": ["Forest"]}),
        json!({"cardTypes": ["Artifact"], "addSubtypes": ["Forest"]}),
        json!({"cardTypes": ["Creature"], "addSubtypes": ["Equipment"]}),
        json!({"cardTypes": ["Land"], "subtypes": ["Forest", "Equipment"]}),
    ] {
        for (place, card) in places(&copying(sources("Artifact"), &except)) {
            cases.push((format!("{except}, {place}"), (place, card)));
        }
    }
    each_case(cases, |(place, card)| {
        assert!(!faults_of(&card).is_empty(), "registered without a fault");
        let mut l = played(card, place, &["Artifact"]);
        assert_eq!((l.life(), l.tokens(), l.counted()), ((23, 20), 0, (1, 0)));
        l.goes_on();
    });
}
